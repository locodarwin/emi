# emi manual

This is the complete description of what emi does, key by key. The
[README](README.md) is the short version; [CONFIG_EXAMPLES.md](CONFIG_EXAMPLES.md)
is the configuration reference. Everything here is checked against the binary:
a test fails if a command in emi's table is missing from this file.

## Starting

```sh
emi notes.md             # open a file
emi a.md b.md c.md       # open several, one tab each; the last is focused
emi                      # reopen the session saved by :save-session
emi --help               # every key and command, briefly
emi --version            # or -V
```

| Flag | Does |
| --- | --- |
| `-k`, `--keymap <name>` | `vim` (the default) or `modeless` |
| `--theme <name>` | `default`, `light` or `minimal` |
| `-V`, `--version` | print the version and exit |
| `--help` | print the usage and exit |

Both settings default to the config file, and a flag beats the file. `EMI_KEYMAP`
in the environment sits between the two: flag, then environment, then file,
then `vim`. An unrecognized keymap anywhere is an error, not a fallback.

`emi` with no arguments reopens the last saved session: the same files,
windows and cursors. With no session saved it prints the usage and exits.

A file that is not valid UTF-8 is refused with a message naming it. A file
with CRLF line endings reads fine; the editor keeps the endings it finds.

### Exit status

`0` on a normal quit. `1` for a usage error, an unreadable file, or a config
file with a mistake in it (the message names the file and the line). `128`
plus the signal number when emi is killed: `143` for SIGTERM, `129` for
SIGHUP, `131` for SIGQUIT. In every one of those cases, and after a panic, the
terminal is handed back the way it was found.

## The screen

```
 notes.md │ other.md                                  ← tab bar: one tab per view
Heading                                   │Other file  ← two windows, side by side,
                                          │             with a border between them
Prose, wrapped to the window's width.     │
                                          │
notes.md  |  Ln 1/40  |  0%  |  wrap      │other.md  |  Ln 12/90  |  13%  |  wrap
```

Every window ends in its own **status line**: the file name, the source line at
the top of the window over the file's line count, how far down the file that
is, and `wrap` when soft wrap is on. A file with unsaved edits wears `[+]` in
front of its name. In the editor the status line shows the mode (`NORMAL`,
`INSERT`, `VISUAL`) and the cursor's column over the line's width instead.

A transient message, such as `wrote notes.md`, appears on the focused window's
last row until the next key.

The **tab bar** lists every view. Two windows on one file are two tabs with the
same name. The active tab is highlighted.

## Reading

Reading is the default mode: the rendered document, with no cursor.

| Key | Does |
| --- | --- |
| `j`, `k`, `↓`, `↑` | scroll one line |
| `PgDn`, `PgUp` | scroll one page |
| `Home`, `End` | top and bottom of the document (`gg` and `G` too, in the vim keymap) |
| `h`, `l` | pan code and tables sideways (see below) |
| `z` | soft wrap on or off, for this window |
| `f` | collapse or expand the frontmatter block |
| `o` | the outline panel |
| `[`, `]` | previous and next heading |
| `/` | search this file |
| `L` | the document's links |
| `F` | jump between a footnote and its definition |
| `M` | reveal the next image's path |
| `S` | reading statistics |
| `D` | problems in this document |
| `R` | find and replace across open files |
| `Space` | tick the first task checkbox in view, and save |
| `i` | edit the source (also `a`, `I`, `A`, `O`, `v`, `V`: see Editing) |
| `:` | the command line |
| `F1`, `Ctrl-Shift-P` | the command palette |
| `q`, `Esc` | quit |

**Soft wrap and panning.** Prose wraps to the window's width. Code blocks,
tables and horizontal rules do not: they keep their columns, and `h`/`l` pan
them sideways when they are wider than the window. The pan applies to those
rows only, so prose stays put while the table beside it moves. With wrap off
(`z`), nothing wraps, so `h`/`l` pan every row, prose included.

**Frontmatter.** A `---`-delimited YAML block at the top of the file renders
as itself, dimmed. `f` collapses it to a single row and back.

### Searching in a file

`/` opens the search bar on the window's last row. Typing filters as you go,
and every match in view is highlighted. `Enter` jumps to the next match and
the bar shows `(n/m)`; `Esc` closes the bar and clears the highlights.

The query is a regular expression, matched without regard to case: `colou?r`
finds both spellings, `^## ` finds the second-level headings, `\d{4}` finds a
year. A query that is not a valid expression yet, which is every query between
typing `(` and typing `)`, is searched as the literal text it is and the bar
says `(literal)` beside it, so the highlight keeps up while you type. Case
folding covers ASCII only: `école` finds `école` and not `École`. A match of
nothing, as `a*` makes at every position, is not counted. Backreferences and
look-around are not supported.

### The outline

`o` opens a panel of every heading down the left of the screen, indented by
level, with the heading nearest the top of the focused window marked. `j`/`k`
or the arrows move, `Enter` jumps to that heading and closes the panel, `o` or
`Esc` close it without moving. `[` and `]` step through headings without
opening the panel.

### Links

`L` lists every link in the document: the text, an arrow, and the target.
`→` marks a local file, `↗` an external URL. `j`/`k` move, `Enter` follows
the selected link in this window, `v` opens it in a new window to the right,
`s` in one below, `y` copies its target, `Esc` or `q` closes the list.

Following a local link opens the file, or offers to create it if there is no
such file (`y` or `Enter` creates it beside the current file; `n`, `q` or
`Esc` declines). Following an external URL copies it to the clipboard: emi
never launches a browser.

A link target is resolved against the current file's directory first, as the
file it names, whatever its extension (`[LICENSE](LICENSE)` opens `LICENSE`).
A bare name with no extension then tries `name.md` beside the file, then any
`name.md` anywhere under the tree root, ignoring case. `[[wikilinks]]` and
`[[target|display text]]` resolve the same way.

### Footnotes and images

Footnotes render as `[1]`, `[2]` in the text and gather at the end of the
document under a rule. `F` jumps from the first reference at or below the top
of the window to its definition, and from a definition back to its first
reference. A footnote defined but never referenced does not render at all.

Images render as `[image: alt text]` placeholders. `M` scrolls the next
placeholder to the top of the window and shows its target in the status
message, cycling through the document's images.

In a terminal that draws kitty graphics - kitty, Ghostty, WezTerm, Konsole -
the picture itself is drawn under its placeholder, as wide as it is up to
the pane's width and at most half the pane tall, keeping its shape. It
scrolls with the text and is cropped at the top of the pane. PNG and JPEG
are decoded; a file that is missing or will not decode stays a placeholder,
and `M` says why. A URL is never fetched. Nothing is drawn under tmux, which
does not pass the pictures through by default, and `images = "off"` in the
config keeps the placeholders everywhere; `images = "kitty"` draws even where
the environment does not say the terminal can.

### Statistics and problems

`S` shows the word count, character count, source line count and an estimated
reading time at about 200 words a minute. Any key closes it.

`D` lists the problems emi can see in the source: a code fence that never
closes, a table row whose cell count disagrees with its delimiter row, a
link to a local file that does not exist, and a word the spellchecker does
not know. `j`/`k` move, `Enter` jumps to the line, `a` adds the selected
misspelling to your word list, `Esc` or `q` closes. Problems are listed in
line order, and nothing inside a fenced code block is a problem.

### Spelling

The spellchecker is a program on your `PATH`: `hunspell` if it is there,
then `aspell`. With neither installed nothing is checked and the problems
list's title says so. Only prose is checked - plain, emphasized, strong,
struck and linked text, headings and table cells - and never code, math,
URLs, paths, frontmatter, or the inside of an embed, whose problems belong
to its own file. A word that is one letter, all capitals or has a capital
inside it (an acronym, a name, an identifier) is left alone. The problems
list's title names the checker, as `spelling: hunspell -l`.

Your own words live in `words` beside the config file, one per line; `a` on
a spelling problem appends to it. A lowercase word in the list also covers
its capitalized form at the start of a sentence. `spell = false` in the
config turns the pass off, and `spell_command` names a checker of your own,
such as `hunspell -d en_GB -l`; see the configuration section.

## Files, tabs and windows

| Key | Does |
| --- | --- |
| `Tab`, `Shift-Tab` | next and previous tab |
| `1`–`9` | go to that tab |
| `Ctrl-P` | fuzzy file picker |
| `Ctrl-B` | file browser |
| `Ctrl-F` | search every file under the tree root |
| `Ctrl-W s` | split: a new window below, on the same file |
| `Ctrl-W v` | split: a new window to the right |
| `Ctrl-W w`, `Ctrl-W p` | focus the next, previous window |
| `Ctrl-W q` | close the focused window |
| `Ctrl-W o` | keep only the focused window |
| `Ctrl-W +`, `Ctrl-W -` | taller, shorter |
| `Ctrl-W <`, `Ctrl-W >` | narrower, wider |
| `Ctrl-W =` | make every window the same size |

A **view** is one tab: a file plus a scroll position, a wrap setting and, in
the editor, a cursor. A **window** is a view on screen. Views that are not in a
window are still tabs; `Tab` or a number brings one into the focused window.
Two windows on one file share its text and its undo history and have their own
cursors.

Side-by-side windows are separated by a `│` border, which the mouse can drag.
Stacked windows are separated by the upper one's status line. A window too
narrow for a border does without one.

**The tree root** is the directory of the first file opened, or `root` in the
config file. The picker, the browser, cross-file search and bare link names
all work within it.

### The picker

`Ctrl-P` lists every markdown file under the root. Type to filter: every
character you type must appear in the path, in order. `↑`/`↓` move, `Enter`
opens the file in the focused window, `Backspace` edits the filter, `Esc`
closes. Letters are filter text here, so `j` and `k` do not move.

### The browser

`Ctrl-B` lists the directory of the current file: subdirectories first,
then markdown files. `j`/`k` or the arrows move, `Enter` opens a file or enters
a directory, `h` or `Backspace` goes up a directory, `Esc` or `q` closes.

### Cross-file search

`Ctrl-F` searches every markdown file under the root as you type and lists the
hits with the file and line. `↑`/`↓` move, `Enter` opens that file at that
line, `Esc` closes. As in the picker, letters are search text, and the
search is literal rather than a regular expression: it runs over every file
in the tree on every keystroke.

## Editing

`i` from the reader drops into the source at the line you were looking at.
`Esc` from the editor returns to the reader, which re-renders the document
from the buffer. Nothing is written to disk until you ask.

### The vim keymap

This is the default. The editor has three modes: **normal** (motions and
operators), **insert** (typing) and **visual** (a selection). The status line
names the current one.

From the reader, `i`, `a`, `I`, `A` and `O` enter insert mode; `v` and `V`
enter visual mode; `:` opens the command line. `o` does not: the reader
spends it on the outline.

Normal mode:

| Key | Does |
| --- | --- |
| `h`, `j`, `k`, `l`, arrows | move |
| `0`, `$`, `Home`, `End` | start and end of line |
| `w`, `b`, `e` | next word, previous word, end of word |
| `gg`, `G` | first line, last line (`G` with a count goes to that line) |
| `PgUp`, `PgDn` | scroll a page |
| `i`, `a` | insert before, after the cursor |
| `I`, `A` | insert at the start, the end of the line |
| `o`, `O` | open a line below, above |
| `x` | delete the character under the cursor |
| `d` + motion, `dd` | delete to the motion, delete the line |
| `c` + motion, `cc` | change: delete, then insert |
| `y` + motion, `yy` | yank (copy) to the motion, yank the line |
| `p`, `P` | paste after, before (a yanked line pastes as a line) |
| `v`, `V` | visual mode, by character or by line |
| `u`, `Ctrl-R` | undo, redo |
| `Ctrl-S` | save |
| `:` | the command line |
| `Esc` | back to the reader |

A count before a motion or an operator repeats it: `3j`, `d2w`, `5x`. The
motions that take an operator are `h`, `j`, `k`, `l`, `0`, `$`, `w`, `b`, `e`
and `G`.

Insert mode: typing inserts; `Enter` breaks the line; `Tab` inserts a tab;
`Backspace` and `Delete` delete; the arrows, `Home` and `End` move; `Ctrl-S`
saves; `Esc` returns to normal mode.

Visual mode: `h`, `j`, `k`, `l`, `w` and `b` extend the selection; `d` or `x`
deletes it, `y` yanks it, `c` deletes it and enters insert mode; `v`, `V` or
`Esc` leaves it.

### The modeless keymap

`emi --keymap=modeless`, or `keymap = "modeless"` in the config file, for
anyone who would rather not learn vim.

Reading works as above, except that `e` or `F2` enters the editor and `:`
opens the command line. In the editor: typing edits; arrows, `Home`, `End`,
`PgUp` and `PgDn` move (the page keys move five lines); `Enter`, `Tab`,
`Backspace` and `Delete` do what they say; `Ctrl-U` undoes and `Ctrl-R`
redoes; `Ctrl-C` copies the current line; `Ctrl-V` pastes; `Ctrl-S` saves;
`Esc` returns to the reader.

### Undo

Every edit is one undo step, including every typed character and every
checkbox toggle. `u` walks back, `Ctrl-R` forward; redo is lost once you make
a new edit. History is per file, so two windows on one file share it.

### Saving and quitting

Saving is always explicit: `Ctrl-S`, `:w`, or `:wall` for every changed file.
A file with unsaved edits shows `[+]` in its status line and its tab.

The one exception is a checkbox toggle, which writes the file as it toggles,
because a tick made while reading is a change you meant to keep. It is still
one undo step; undoing it leaves the file modified against disk until the
next save, which `[+]` shows.

`q` or `Esc` in the reader quits. With unsaved edits, a prompt names the files
and waits: `w` writes them all and quits, `q` quits without writing, and any
other key cancels. `:q!` quits without asking.

### Tasks

`- [ ]` and `- [x]` items render as `☐` and `☑`. `Space` in the reader ticks
the first checkbox in view and saves; a click ticks the one clicked. Only a
real task line is toggled: a `[ ]` in prose is left alone.

## Find and replace

`R` opens a find-and-replace across every open file. It has a **Find** field,
a **Replace** field and a **list** of occurrences. `Tab` and `Shift-Tab` move
between the three; typing edits the field you are in, and `Enter` in a field
moves to the list. In the list, `j`/`k` or the arrows move, `Space` ticks or
unticks an occurrence, `a` ticks or unticks all of them, and `Enter` asks for
confirmation; `y` or `Enter` then replaces every ticked occurrence and writes
the files, `n` or `Esc` declines. `Esc` or `q` in the list closes the overlay.
Matching is literal and case-sensitive.

## The command line and the palette

`:` opens a command line on the focused window's last row. Type a command
name and `Enter`; `Backspace` edits, `Esc` cancels. `F1` or `Ctrl-Shift-P`
opens the **palette**, which lists every command with its description and
key. Type to filter it, `↑`/`↓` (or `PgUp`/`PgDn`) move, `Enter` runs,
`Esc` closes.

Every command below can be typed after `:`, picked from the palette, or bound
to a key in the config file.

| Command | Key | Does |
| --- | --- | --- |
| `:save`, `:w` | `Ctrl-S` | write this file |
| `:save-all`, `:wall` | | write every changed file |
| `:quit`, `:q` | `q` | leave, asking about unsaved changes |
| `:quit-force`, `:q!` | | leave without writing anything |
| `:copy-plain`, `:copy plain` | | copy the rendered view as plain text |
| `:copy-ansi`, `:copy ansi` | | copy the rendered view with color |
| `:copy-source`, `:copy source` | | copy the raw source |
| `:export-html`, `:export html` | | write this file as standalone HTML |
| `:export-pdf`, `:export pdf` | | write this file as a PDF, through a converter |
| `:next-view`, `:previous-view` | `Tab`, `Shift-Tab` | focus the next, previous view |
| `:split-below`, `:split-right` | `Ctrl-W s`, `Ctrl-W v` | split the window |
| `:close-window` | `Ctrl-W q` | close the focused window |
| `:keep-only` | `Ctrl-W o` | close every other window |
| `:next-window`, `:previous-window` | `Ctrl-W w`, `Ctrl-W p` | focus the next, previous window |
| `:equalize` | `Ctrl-W =` | make every window the same size |
| `:scroll-down`, `:scroll-up` | `j`, `k` | scroll one line |
| `:page-down`, `:page-up` | `PgDn`, `PgUp` | scroll one page |
| `:top`, `:bottom` | `Home`, `End` (vim: `gg`, `G`) | go to the top, the end |
| `:toggle-wrap` | `z` | soft wrap on or off for this view |
| `:toggle-frontmatter` | `f` | collapse or expand the frontmatter |
| `:outline` | `o` | the heading outline |
| `:footnote-jump` | `F` | between a footnote and its definition |
| `:image-path` | `M` | reveal the next image's path |
| `:next-heading`, `:previous-heading` | `]`, `[` | jump to a heading |
| `:search` | `/` | search this file |
| `:stats` | `S` | reading statistics |
| `:diagnostics` | `D` | problems in this document |
| `:links` | `L` | this document's links |
| `:replace` | `R` | find and replace across open files |
| `:toggle-task` | `Space` | tick the first task checkbox in view |
| `:picker` | `Ctrl-P` | fuzzy file picker |
| `:browser` | `Ctrl-B` | file browser |
| `:cross-file-search` | `Ctrl-F` | search every file in the tree |
| `:edit` | `i` | edit the source |
| `:read` | `Esc` | back to the rendered view |
| `:undo`, `:redo` | `u`, `Ctrl-R` | undo, redo |
| `:yank-line` | `yy` | copy this line |
| `:paste`, `:paste-before` | `p`, `P` | paste after, before the cursor |
| `:copy` | `Ctrl-C` | copy the selection, or this line (modeless) |
| `:theme-default`, `:theme-light`, `:theme-minimal` | | switch theme for this run |
| `:keymap-vim`, `:keymap-modeless` | | switch keymap for this run |
| `:save-session` | | remember these files, windows and cursors |
| `:clear-session` | | forget the saved session |

A theme or keymap switched this way lasts for the run; the config file is not
rewritten.

## The mouse

On by default. The wheel scrolls the window under the pointer, without moving
the focus. A click on a window focuses it; a click on a link follows it, on a
checkbox ticks it, in the editor places the cursor, and on a tab selects it. A
press on the `│` border between two side-by-side windows and a drag moves it.
A click on prose does nothing but focus. While an overlay is open the mouse
does nothing at all.

While emi is holding the mouse, the terminal's own click-and-drag text
selection goes to emi instead. Most terminals give it back on Shift-drag, and
emi's own copying never needed the mouse; `mouse = false` in the config file
turns mouse handling off entirely.

## Copy and paste

Copying is in-band: emi writes the clipboard through the terminal (OSC 52), so
it reaches your desktop clipboard even over ssh, and under tmux with
`set-clipboard on`. `yy`, `y` + motion and `y` in visual mode copy source;
`:copy plain` copies the rendered document as text, `:copy ansi` with the
reader's colors, and `:copy source` the raw file.

Pasting is the one thing emi runs another program for, because no terminal
escape sequence can read a clipboard back. `p` and `P` paste what emi last
copied; with nothing copied this session they ask the system clipboard through
`pbpaste`, `wl-paste` or `xclip`, whichever is present, and do nothing if none
is.

## Export

`:export-html` writes `notes.html` beside `notes.md`: one file, styles
included, nothing fetched from anywhere, in the theme you are reading in. Code
blocks are highlighted the same way the screen highlights them. An existing
file of that name is overwritten.

`:export-pdf` writes that HTML to a temporary file and hands it to the first
converter it finds on `PATH`: `weasyprint`, then a headless `chromium` (under
any of `chromium`, `chromium-browser`, `google-chrome`, `chrome`), then
`wkhtmltopdf`, then `pandoc`. With none installed it keeps the HTML as
`notes.html` and says which four it looked for. `pdf_command` under `[export]`
in the config file replaces the probe with a command of your own; see
CONFIG_EXAMPLES.md. A converter that is installed and fails is reported, not
walked past.

## Configuration

`$XDG_CONFIG_HOME/emi/config.toml`, falling back to `~/.config/emi/config.toml`.
Every key is optional; a missing file is fine and a wrong one is an error that
names the file.

| Key | Default | Does |
| --- | --- | --- |
| `keymap` | `"vim"` | or `"modeless"` (`"cua"` is the same) |
| `theme` | `"default"` | or `"light"`, or `"minimal"` (weight and style, no color); `"catppuccin"` is `"default"` |
| `wrap` | `true` | whether a new view soft-wraps |
| `mouse` | `true` | whether emi handles the mouse |
| `spell` | `true` | whether prose is spellchecked into the problems list |
| `spell_command` | unset | a checker that reads words on stdin and prints the misspelled ones; replaces the probe |
| `images` | `"auto"` | `"kitty"` or `"off"`: whether pictures are drawn inline |
| `tab_width` | `4` | columns a tab is drawn across, in the editor and in code blocks |
| `root` | the first file's directory | the tree root; `~` expands |
| `[export] pdf_command` | unset | a converter template with `{html}` and `{pdf}` |
| `[keys.normal]`, `[keys.insert]` | | key = command name, by mode |

[CONFIG_EXAMPLES.md](CONFIG_EXAMPLES.md) has the precedence rules, the
keybinding syntax and worked examples.

### Sessions

`:save-session` writes `session.toml` beside the config file: the open files,
every view, the window layout as fractions of the screen, and each view's
scroll and cursor. `emi` with no arguments restores it, reporting any file
that has gone missing. `:clear-session` deletes it.

## What emi renders

CommonMark plus the GitHub extensions: tables, task lists, strikethrough,
autolinks. On top of that:

- **Callouts.** `> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` and
  `[!CAUTION]` blockquotes render with a tinted bar and a title row; `> [!NOTE]
  A title of my own` overrides the title. An unknown type stays an ordinary
  quote.
- **Math.** `$x$` inline and `$$...$$` on its own lines render styled. A single
  `$` opens math only when no space follows it and no digit follows the
  closer, which is how `$5 to $10` stays prose and `$HOME/$USER` does not;
  put a shell variable in backticks.
- **Footnotes.** `[^name]` and `[^name]: text`, numbered in order of first
  reference and gathered at the end.
- **Wikilinks and embeds.** `[[note]]` links; `![[note]]` on a line of its own
  transcludes that file behind a `┊` gutter, and `![[note#Heading]]` takes
  one section. Four levels deep, and a file that would embed itself, directly
  or around a loop, is reported in place rather than followed.
- **Frontmatter.** A leading `---` YAML block, shown dimmed and collapsible.
- **Images.** As `[image: alt]` placeholders; `M` reveals the target.
- **Syntax highlighting** in fenced code blocks naming AutoIt (`au3`), C, C++
  (`cpp`), C# (`cs`), Markdown (`md`), Python (`py`), Rust (`rs`), shell
  (`sh`, `bash`), JSON, TOML or YAML (`yml`). A fence naming anything else
  keeps the plain look rather than being guessed at.

Raw HTML in the source is shown as code. A tab inside a code block is drawn
as `tab_width` columns, the same width the editor gives it.

## Terminal matters

**Color.** emi detects the terminal's color depth once at startup and reduces
every color to it: 24-bit where the terminal says so, else 256, else 16. The
`minimal` theme uses no color at all, only bold, italic and underline, so it
cannot clash with a terminal's own palette.

**Pictures.** The kitty graphics protocol, decided from the environment:
`TERM=xterm-kitty` or `xterm-ghostty`, `KITTY_WINDOW_ID`, `KONSOLE_VERSION`,
or a `TERM_PROGRAM` of WezTerm or ghostty, and never with `TMUX` set. emi
needs the terminal's cell size in pixels, which it reads from the window
size; a terminal that reports none shows placeholders. Pictures are sent
once each, at most 1024 pixels on the longer side, and placed again whenever
the screen moves.

**Wide characters.** CJK text, emoji and combining marks occupy the columns
they take up, by grapheme cluster: a family emoji joined with ZWJ is one
glyph in two columns, in the reader, the editor and the cursor's motions.
Terminals disagree about such sequences; emi draws them as kitty does.

**Small terminals.** emi draws nothing in a terminal with no columns or rows
and waits for a resize; from 1x1 up it draws what fits.

**Leaving the terminal as it was found.** Quitting, a panic and a kill
(SIGTERM, SIGHUP, SIGQUIT) all leave the alternate screen, release the mouse
and restore the terminal's mode, and a panic prints its message where you can
read it. `Ctrl-C` is a key to emi, not a signal.

## Development

`make test` runs the gate: `cargo fmt --check`, `cargo clippy --all-targets
-- -D warnings`, `cargo test`. Rendering and every overlay are locked by
golden screens under `tests/golden`, regenerated with `EMI_UPDATE_GOLDEN=1
cargo test --test golden`. [ROADMAP.md](ROADMAP.md) is the plan and the record
of decisions; [HANDOFF.md](HANDOFF.md) is the briefing for the next builder.

Two things the gate cannot see. `tests/corpus.rs`, ignored by default, runs
every pure stage over a directory of real markdown files:
`EMI_CORPUS=<dir> cargo test --release --test corpus -- --ignored --nocapture`.
And `tools/pty_screen.py` drives the binary in a pty and prints the screen
it drew, reconstructed with the `pyte` emulator: `tools/pty_screen.py
target/release/emi notes.md "D,j,Enter" 80x24`. It is how every defect the
goldens had frozen in as correct was found.

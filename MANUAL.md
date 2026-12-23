# emi manual

This is the complete description of what emi does, key by key. The
[README](README.md) is the short version; [CONFIG_EXAMPLES.md](CONFIG_EXAMPLES.md)
is the configuration reference. Everything here is checked against the binary:
a test fails if a command in emi's table is missing from this file.

## Starting

```sh
emi notes.md             # open a file
emi a.md b.md c.md       # open several, one tab each; the last is focused
emi plan.md              # not there yet: start it
emi                      # reopen the session saved by :save-session
emi --help               # every key and command, briefly (Ctrl-? inside emi)
emi --version            # or -V
```

| Flag | Does |
| --- | --- |
| `--theme <name>` | `default`, `light` or `minimal` |
| `-V`, `--version` | print the version and exit |
| `--help` | print the usage and exit |

The theme defaults to the config file's, and the flag beats the file.

`emi` by itself starts a new file, ready to type in. It is called
`untitled.md` until its first save, which asks for its name; opening another
file before typing anything replaces it. If a session has been saved, `emi`
reopens that instead: the same files, windows and cursors.

A name that is not there yet starts that file: it opens empty, ready to type
in, and `Ctrl-S` makes it. Quitting without typing leaves nothing behind. The
folder has to be there already.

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
  File   Edit   View   Go   Window   Help         ← menu bar: Alt-letter or F10
  Files            │▌ notes.md                      │  Headings
                   │                                │
  ~/notes          │  Heading                       │  Heading
  ▾ trips          │                                │    Second
      norway.md    │  Prose, wrapped to the         │    Third
  ▸ recipes        │  window's width.               │
    ideas.md  [+]  │                                │
    notes.md       │    • a list, two columns in    │
                   │                                │
 READ  notes.md                             wrap    Ln 1 of 40    Top
```

Every window starts with a **title strip**: the file name, with `[+]` in front
while it holds unsaved edits. The strip of the window that has the keys is lit,
with a mark at its start; the others are dim. A thin line stands between two
windows side by side.

The **status bar** is the bottom row, and speaks for the window that has the
keys. It starts with `READ`, `EDIT`, or `SELECT` while something is selected,
then the file name. While a panel has the keys it names the panel, and the
main things its keys do. At the right the reader shows `wrap` when soft wrap is on,
the source line at the top of the window, and how far down the page that is
(`All` when it all fits); the editor shows the cursor's line and column and
how many lines there are.

A transient message, such as `wrote notes.md`, takes the file name's place
until the next key, or, while an overlay is open, sits in the overlay's bottom
edge. The search bar, the `:` line and the questions emi asks take the whole
row while they are up.

There is a **panel** for each side of the documents: **Files** on the left,
hidden until you ask for it, and **Headings** on the right. `Alt-B` and
`Ctrl-T` show and hide them, `Alt-P` trades their sides, and `Shift-Tab` goes
to them; see [Files](#files) and [Headings](#headings). The **menu bar** is
the top row; see [The menus](#the-menus).

A **tab bar** appears under the menus while some open file is not in a window,
and lists every view; otherwise each name is already on a title strip. Two
windows on one file are two tabs with the same name. The active tab is
highlighted.

## Reading

Reading is the default: the rendered document, with no cursor. Nothing
here is a letter. The reader takes no typing, and a letter that did
something would surprise anyone who expected a viewer to behave like one.

On the page a heading is its text alone, bold, in a colour the prose never
uses - peach for the top two levels and mauve below in the default theme,
level one underlined - so it reads as a heading without its `#` marks; the
Headings panel says the level. A list sits two columns in from the prose around
it, bullets, numbers and task boxes alike; a nested list hangs under its
parent's text. Emphasis, code, links and the rest render without their
markup.

| Key | Does |
| --- | --- |
| `Up`, `Down` | scroll one line |
| `PgUp`, `PgDn` | scroll one page |
| `Home`, `End` | top and bottom of the document |
| `Left`, `Right` | pan code and tables sideways (see below) |
| `Enter`, `F2`, `Ctrl-E` | edit, at the line at the top of the window |
| `Ctrl-F` | find in this file; `F3` and `Shift-F3` next and previous |
| `Ctrl-T`, `Alt-B` | hide or show the Headings panel, the Files panel |
| `Alt-P` | trade the panels' sides |
| `Ctrl-Up`, `Ctrl-Down` | previous and next heading |
| `Ctrl-L` | the document's links |
| `Ctrl-R` | find and replace across open files |
| `Ctrl-C` | copy the rendered page as text; `Alt-C` copies the raw source |
| `F4` | reading statistics |
| `Alt-J` | jump between a footnote and its definition |
| `F7`, `F8` | export as HTML, as PDF |
| `Alt-T` | the next theme |
| `F9` | save the session |
| `Alt-Z` | soft wrap on or off, for this window |
| `Alt-M` | collapse or expand the frontmatter block |
| `Alt-I` | reveal the next image's path |
| `Space` | tick the first task checkbox in view, and save |
| `:` | the command line |
| `F10` | the menus; `Alt` with a menu's first letter opens that one |
| `Ctrl-?` | help: every key and command, in a window with a page each for the keys that work everywhere, reading, editing, the Files panel and the `:` commands; `Left`/`Right` turn the pages (`Ctrl-/` is the same chord; either closes it again); on a narrow screen the rows wrap |
| `Esc` | close whatever is open; with nothing open, nothing |

Every command has a key, and a `[keys.reader]` entry in the config file can
move any of them; `F1` opens the same help `Ctrl-?` does.

**Soft wrap and panning.** Prose wraps to the window's width. Code blocks,
tables and horizontal rules do not: they keep their columns, and `Left`/
`Right` pan them sideways when they are wider than the window. The pan
applies to those rows only, so prose stays put while the table beside it
moves. With wrap off (`Alt-Z`), nothing wraps, so `Left`/`Right` pan every
row, prose included.

**Frontmatter.** A `---`-delimited YAML block at the top of the file renders
as itself, dimmed. `Alt-M` collapses it to a single row and back.

### Searching in a file

`Ctrl-F` opens the search bar on the bottom row, from the reader or the
editor. Typing filters as you go, and every match in view is
highlighted. `Enter` jumps to the next match and the bar shows `(n/m)`;
`Esc` closes the bar and the highlights. The search is remembered: `F3` and
`Shift-F3` go to the next and previous match with the bar closed, and say
which in the status bar. In the editor a match is where the cursor goes.

The query is a regular expression, matched without regard to case: `colou?r`
finds both spellings, `^## ` finds the second-level headings, `\d{4}` finds a
year. A query that is not a valid expression yet, which is every query between
typing `(` and typing `)`, is searched as the literal text it is and the bar
says `(literal)` beside it, so the highlight keeps up while you type. Case
folding covers ASCII only: `école` finds `école` and not `École`. A match of
nothing, as `a*` makes at every position, is not counted. Backreferences and
look-around are not supported.

### Headings

A panel of every heading, indented by level, stands beside the document from
the start, with the heading at the top of the focused window marked as you
read. `Ctrl-T` hides and shows it (`outline = false` in the config file starts
without it). `Tab` or `Shift-Tab` puts the keys in it, where the arrows,
`PgUp`/`PgDn` and `Home`/`End` move, `Enter` jumps to that heading and gives
the keys back to the document, and `Esc` gives them back without moving. A
click on an entry jumps too. In the reader `Ctrl-Up` and `Ctrl-Down` step
through headings without touching the panel.

### Links

`Ctrl-L` lists every link in the document: the text, an arrow, and the
target. `→` marks a local file, `↗` an external URL. The arrows move, `Enter`
follows the selected link in this window, `Alt-R` opens it in a new window to
the right, `Alt-S` in one below, `Ctrl-C` copies its target, `Esc` closes the
list.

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
document under a rule. The footnote jump goes from the first reference at or below the top
of the window to its definition, and from a definition back to its first
reference; `Alt-J` or `:footnote-jump`, with no
key of its own. A footnote defined but never referenced does not render at all.

Images render as `[image: alt text]` placeholders. `Alt-I` scrolls the next
placeholder to the top of the window and shows its target in the status
message, cycling through the document's images.

In a terminal that draws kitty graphics - kitty, Ghostty, WezTerm, Konsole -
the picture itself is drawn under its placeholder, as wide as it is up to
the pane's width and at most half the pane tall, keeping its shape. It stays
there while you edit, and goes or comes as you type its name. It
scrolls with the text and is cropped at the top of the pane. PNG and JPEG
are decoded; a file that is missing or will not decode stays a placeholder,
and `Alt-I` says why. A URL is never fetched. Nothing is drawn under tmux, which
does not pass the pictures through by default, and `images = "off"` in the
config keeps the placeholders everywhere; `images = "kitty"` draws even where
the environment does not say the terminal can.

### Statistics

`F4` or `:stats` shows the word count, character count, source line count
and an estimated reading time at about 200 words a minute. Any key closes it.

## Files, tabs and windows

| Key | Does |
| --- | --- |
| `Ctrl-PgDn`, `Ctrl-PgUp` | next and previous tab |
| `Alt-1`..`Alt-9` | go to that tab |
| `Ctrl-O` | open a file by typing part of its name |
| `Alt-B` | the Files panel: open, make, rename, move and delete files |
| `Ctrl-G` | search every file under the tree root |
| `Alt-S` | split: a new window below, on the same file |
| `Alt-R` | split: a new window to the right |
| `Tab`, `Shift-Tab` | next and previous window or panel (in the editor `Tab` is a tab, and `Shift-Tab` leaves) |
| `Alt-Shift-Left`, `Alt-Shift-Right`, `Alt-Shift-Up`, `Alt-Shift-Down` | move the window's edge that way |
| `Ctrl-W` | close the focused window; the last one asks as `Ctrl-Q` does, and the only window on a file with unsaved edits stays, with a message |
| `Alt-O` | keep only the focused window; files with unsaved changes stay as tabs |
| `Alt-0` | every window the same size |

A **view** is one tab: a file plus a scroll position, a wrap setting and, in
the editor, a cursor. A **window** is a view on screen. Views that are not in a
window are still tabs; `Ctrl-PgDn` or `Alt` and a number brings one into the focused window.
Two windows on one file share its text and its undo history and have their own
cursors.

`Tab` goes across the screen and round: the panel on the left, the windows in
the order they are read in, the panel on the right. `Shift-Tab` goes the other
way, so from a document it is Files, then Headings, then back. `Alt-Shift` and an arrow
moves the nearest edge of the window you are in the way the arrow points; the
mouse drags the line between a side-by-side pair. Some terminals keep `Alt`
and an arrow for panes of their own, and then emi never sees it: the Window
menu resizes too.

**The tree root** is the directory of the first file opened, or `root` in the
config file. The Files panel, the picker, cross-file search and bare link names
all work within it.

### Files

The Files panel shows the tree root and what is in it: folders first, then
markdown files, then everything else, dimmed. The file in the focused window
is marked, and one with unsaved changes wears a `[+]`. Names that start with a
dot are left out. The panel notices files that come and go on disk.

`Alt-B` shows and hides it, and gives it the keys as it appears; while it is
there `Shift-Tab` from a document goes to it too. Its keys:

| Key | Does |
| --- | --- |
| `Up`, `Down`, `PgUp`, `PgDn`, `Home`, `End` | move |
| `Right`, `Left` | open a folder, close it; `Left` on a file goes to its folder, and on the first row moves the panel up a folder |
| a letter | go to the next name that starts with it |
| `Enter` | open the file in the focused window, or open or close the folder |
| `Alt-R`, `Alt-S` | open the file in a window to the right, below |
| `Ctrl-N`, `Alt-N` | a new file, a new folder, in the selected folder |
| `F2` | rename, typing over the name; `Enter` does it, `Esc` does not |
| `Ctrl-X`, `Ctrl-C` | cut, copy the file or folder |
| `Ctrl-V` | paste it in the selected folder |
| `Delete` | move it to the trash, after asking |
| `Shift-F10` | the menu of all these, which a right-click opens too |
| `Esc` | back to the document |

A new file with no extension in its name is given `.md`. A file you have open
stays open, unsaved changes and all, when you rename or move it or a folder it
is in. Links to it in other files are not rewritten.

**Nothing here writes over a file.** A new name, or a move, that lands on one
that exists is refused, and so is one that an open file not saved yet is to
have. A copy is called `name copy.md` instead. What is deleted goes to the
desktop's trash, where a file manager can put it back; the window it was in
closes, unless it held unsaved changes, which stay. If there is no trash for
that disk, emi says so and asks again before deleting for good.

`Alt-P` trades the sides of Files and Headings, and emi remembers which way
round they were, in `$XDG_STATE_HOME/emi/state.toml` or
`~/.local/state/emi/state.toml`. With one of them hidden, the other moves to
the opposite side. On a screen under ninety columns only the last one used is
shown, and hiding it leaves the document the whole width; under twenty there
is no room for either. In the config file `files = true` starts with Files
showing, and `outline = false` without Headings.

### The picker

`Ctrl-O` lists every markdown file under the root. Type to filter: every
character you type must appear in the path, in order. `↑`/`↓` move, `Enter`
opens the file in the focused window, `Backspace` edits the filter, `Esc`
closes.

### Cross-file search

`Ctrl-G` searches every markdown file under the root as you type and lists
the hits with the file and line. `↑`/`↓` move, `Enter` opens that file at
that line, `Esc` closes. The search is literal rather than a regular
expression: it runs over every file in the tree on every keystroke.

## Editing

`Enter`, `F2` or `Ctrl-E` from the reader starts editing at the line you were
looking at. `Esc`, `F2` or `Ctrl-E` from the editor returns to the reader.
Nothing is written to disk until you ask.

**The page renders as you type.** The line the cursor is on shows its
markdown, `# Title` or `**bold**`, in the colors it will have; every other
line looks as it does in the reader. Move off a line, with `Enter`, an arrow
or a click, and it renders. Every line of the file keeps a line on screen, so
blank lines are all there and nothing jumps: the fences around a code block
are blank until the cursor is inside it, and a line that renders to nothing,
such as a link definition, is shown as typed. A click on rendered text puts
the cursor at the character clicked. In a file of more than 4,000 lines the
effect of a line on the lines around it shows once the cursor leaves it.

The Headings panel lists headings as they are typed, marks the one the cursor is
under, and moves the cursor to the one you pick.

Long lines wrap, and `Up` and `Down` move by the lines on screen. With wrap
off (`Alt-Z`, here as in the reader) they run past the edge and the window
follows the cursor sideways.

**Lists go on by themselves.** `Enter` at the end of an item starts the next
one: the same bullet, the next number, or an empty checkbox. `Enter` on an item
with nothing in it ends the list, or in a list inside another steps out to the
outer one. In the middle of an item it takes the rest of the line along, and
one `Ctrl-Z` takes any of it back. In a code block it is only a line break.

The editor has one state. Typing inserts; there is no mode to enter first and
none to leave. The status bar reads `EDIT`, or `SELECT` while something is
selected.

| Key | Does |
| --- | --- |
| typing | inserts at the cursor, replacing the selection if there is one |
| `Enter`, `Tab` | break the line or start the next list item, insert a tab |
| `Shift-Tab` | go to the previous window or panel |
| `Backspace`, `Delete` | delete before or under the cursor, or the selection |
| arrows | move; `Alt-Z` turns wrap on or off |
| `Home`, `End` | start and end of the line |
| `Ctrl-Home`, `Ctrl-End` | start and end of the file |
| `PgUp`, `PgDn` | move a page |
| `Shift` + any of those | select from where the cursor was |
| `Ctrl-Shift-Left`, `Ctrl-Shift-Right` | select by word |
| `Ctrl-A` | select all |
| `Ctrl-C`, `Ctrl-X` | copy, cut the selection, or the line when nothing is selected |
| `Ctrl-V` | paste, replacing the selection if there is one |
| `Ctrl-K` | delete the line |
| `Ctrl-Z`, `Ctrl-Y` | undo, redo |
| `Ctrl-F` | find, moving the cursor; `F3`, `Shift-F3` next and previous match |
| `Ctrl-S` | save |
| `Esc`, `F2`, `Ctrl-E` | back to the reader |

A selection runs from where it started to the cursor, and a movement without
`Shift` drops it. The mouse draws one too: a drag, a double-click on a word,
a triple-click on a line, or `Shift` with a click; see [The
mouse](#the-mouse). The chords that work everywhere - the picker,
the panels, the tabs, the windows, quitting - work here too; `:` types a
colon, so the command line is the reader's.

### Undo

Every edit is one undo step, including every typed character and every
checkbox toggle; replacing a selection by typing or pasting is one step too.
`Ctrl-Z` walks back, `Ctrl-Y` forward; redo is lost once you make a new
edit. History is per file, so two windows on one file share it.

### Saving and quitting

Saving is always explicit: `Ctrl-S`, `:w`, or `:wall` for every changed file.
A file with unsaved edits shows `[+]` in its title and its tab.

The one exception is a checkbox toggle, which writes the file as it toggles,
because a tick made while reading is a change you meant to keep. It is still
one undo step; undoing it leaves the file modified against disk until the
next save, which `[+]` shows.

`Ctrl-Q` quits, from anywhere. With unsaved edits, a prompt names the files
and waits: `s` saves them all and quits, `q` quits without writing, and `Esc`
or any other key cancels. `:q!` quits without asking. `Esc` never quits: it
closes whatever is open, and with nothing open does nothing.

### Tasks

`- [ ]` and `- [x]` items render as `☐` and `☑`. `Space` in the reader ticks
the first checkbox in view and saves; a click ticks the one clicked. Only a
real task line is toggled: a `[ ]` in prose is left alone.

## Find and replace

`Ctrl-R` opens a find-and-replace across every open file. It has a **Find**
field, a **Replace** field and a **list** of occurrences. `Tab` and
`Shift-Tab` move between the three; typing edits the field you are in, and
`Enter` in a field moves to the list. In the list, the arrows move, `Space`
ticks or unticks an occurrence, `Ctrl-A` ticks or unticks all of them, and
`Enter` asks for confirmation; `y` or `Enter` then replaces every ticked
occurrence and writes the files, `n` or `Esc` declines. `Esc` in the list
closes the overlay.
Matching is literal and case-sensitive.

## The menus

The top row is a menu bar: `File`, `Edit`, `View`, `Go`, `Window`, `Help`.
`Alt` with a menu's first letter opens it from anywhere, and so does a click
on its name; `F10` (the `menu` command) opens the first. Every item is a
command from the table below under a short name, with its key beside it, so
the menus are where to look up a key. A `…` marks an item that asks for
something first, and a `✓` a switch that is on. `Left`/`Right` move between
menus, `Up`/`Down` within one,
`Enter` runs the item and closes the menu, `Esc` closes it, a click on an
item runs it, the wheel moves the highlight, a click anywhere else closes
it. A letter does nothing in a
menu, as nowhere else outside a text field. `menu = false` in the config
file takes the row back; the `Alt` letters and `F10` still work, and the
menu drops from where the bar would be.

| Menu | Holds |
| --- | --- |
| File | New, Open; Save, Save as, Save all; Export as HTML, Export as PDF; Save session, Clear session; Close, Quit |
| Edit | Edit source; Undo, Redo; Cut, Copy, Paste; Select all, Delete line; Find, Find next, Find previous, Replace, Find in files |
| View | Soft wrap, Frontmatter; Files, Headings, Swap sides; Links, Statistics, Image path; Next theme |
| Go | Next heading, Previous heading, Footnote; Top, Bottom; Next tab, Previous tab |
| Window | Split below, Split right; Next window, Previous window; Resize left, right, up, down, Equal sizes; Only this window, Close |
| Help | Keyboard help |

## New files and Save as

`Ctrl-N` starts an empty file in the editor, called `untitled.md` until it is
saved. Nothing is written before that: the first `Ctrl-S` opens the Save as
box, and closing its only window with something typed in it is refused, as
for any unsaved file.

`F12` opens the Save as box on any file. The file's full path is in it to
edit, with the cursor keys, `Home`, `End`, `Backspace` and `Delete`; `Enter`
saves and `Esc` cancels. A name with no folder lands beside the current file,
and `~/` is your home directory. If the file is already there, emi asks before
replacing it. A folder that does not exist, or a file open in another tab, is
refused with the reason, and what you typed stays. After it, the tab is the
new file's, and the old one is as it was last saved.

Answering "save all and quit" with a new file among the unsaved ones asks for
its name and then quits; `Esc` there calls the quit off.

## The command line

`:` opens a command line on the focused window's last content row. Type a
command name and `Enter`; `Backspace` edits, `Esc` cancels. The help
(`Ctrl-?` or `F1`) lists every command on its Commands page.

Every command below can be typed after `:` or bound to a key in the config
file; most have a key already.

| Command | Key | Does |
| --- | --- | --- |
| `:save`, `:w` | `Ctrl-S` | write this file |
| `:save-as` | `F12` | write this file under another name |
| `:new` | `Ctrl-N` | start an empty file |
| `:save-all`, `:wall` | | write every changed file |
| `:quit`, `:q` | `Ctrl-Q` | leave, asking about unsaved changes |
| `:quit-force`, `:q!` | | leave without writing anything |
| `:copy-plain`, `:copy plain` | `Ctrl-C` in the reader | copy the rendered view as plain text |
| `:copy-ansi`, `:copy ansi` | | copy the rendered view with color |
| `:copy-source`, `:copy source` | `Alt-C` | copy the raw source |
| `:export-html`, `:export html` | `F7` | write this file as standalone HTML |
| `:export-pdf`, `:export pdf` | `F8` | write this file as a PDF, through a converter |
| `:next-view`, `:previous-view` | `Ctrl-PgDn`, `Ctrl-PgUp` | focus the next, previous view |
| `:split-below`, `:split-right` | `Alt-S`, `Alt-R` | split the window |
| `:close-window` | `Ctrl-W` | close the focused window (the last one quits, asking about unsaved edits; a window holding the only copy of unsaved edits stays) |
| `:keep-only` | `Alt-O` | close every other window |
| `:next-window`, `:previous-window` | `Tab`, `Shift-Tab` | go to the next, previous window |
| `:equalize` | `Alt-0` | make every window the same size |
| `:resize-left`, `:resize-right`, `:resize-up`, `:resize-down` | `Alt-Shift` + an arrow | move the window's edge that way |
| `:scroll-down`, `:scroll-up` | `Down`, `Up` | scroll one line |
| `:page-down`, `:page-up` | `PgDn`, `PgUp` | scroll one page |
| `:top`, `:bottom` | `Home`, `End` | go to the top, the end |
| `:toggle-wrap` | `Alt-Z` | soft wrap on or off for this view |
| `:toggle-frontmatter` | `Alt-M` | collapse or expand the frontmatter |
| `:files` | `Alt-B` | hide or show the Files panel |
| `:outline` | `Ctrl-T` | hide or show the Headings panel |
| `:swap-panels` | `Alt-P` | trade the panels' sides |
| `:footnote-jump` | `Alt-J` | between a footnote and its definition |
| `:image-path` | `Alt-I` | reveal the next image's path |
| `:next-heading`, `:previous-heading` | `Ctrl-Down`, `Ctrl-Up` | jump to a heading |
| `:search` | `Ctrl-F` | search this file |
| `:find-next`, `:find-previous` | `F3`, `Shift-F3` | the next, previous match of the last search |
| `:stats` | `F4` | reading statistics |
| `:links` | `Ctrl-L` | this document's links |
| `:replace` | `Ctrl-R` | find and replace across open files |
| `:toggle-task` | `Space` | tick the first task checkbox in view |
| `:picker` | `Ctrl-O` | open a file by typing part of its name |
| `:cross-file-search` | `Ctrl-G` | search every file in the tree |
| `:help` | `Ctrl-?` | every key and command, in a window of five pages |
| `:menu` | `F10` | the menus, opened at File |
| `:edit` | `Enter` | edit the file |
| `:read` | `Esc` | back to the rendered view |
| `:undo`, `:redo` | `Ctrl-Z`, `Ctrl-Y` | undo, redo |
| `:paste` | `Ctrl-V` | paste at the cursor |
| `:copy` | `Ctrl-C` | copy the selection, or this line |
| `:cut` | `Ctrl-X` | cut the selection, or this line |
| `:select-all` | `Ctrl-A` | select the whole file |
| `:delete-line` | `Ctrl-K` | delete this line |
| `:theme-next` | `Alt-T` | the next theme: default, light, minimal, round again |
| `:theme-default`, `:theme-light`, `:theme-minimal` | | that theme, for this run |
| `:save-session` | `F9` | remember these files, windows and cursors |
| `:clear-session` | | forget the saved session |

A theme switched this way lasts for the run; the config file is not
rewritten. `light` paints its own light page, on a dark terminal too; the
other two leave the background to the terminal.

## The mouse

On by default. The wheel scrolls the window under the pointer, without moving
the focus. A click on a window focuses it; a click on a link follows it, on a
checkbox ticks it, on a tab selects it, on a heading in the Headings panel
jumps to it, and on a file in the Files panel opens it. A right-click on a
file opens its menu.
A press on the line between two side-by-side windows and a drag moves it. A
click on prose does nothing but focus.

While an overlay is open the mouse talks to it, as the keys do. In the
picker, the file search, the links and the replace list a
click on a row selects it, and a click on the selected row does what `Enter`
does there - opens the file or the link, jumps to the
hit - except in the replace list, where it ticks the row as `Space` does;
a press that slides down the list moves the selection with it and opens
nothing. In the help a click on a tab opens that page. The wheel moves a list's
selection a row at a time, stopping at the ends, and scrolls the help. A
click outside the overlay's box closes it, as `Esc` does, and a click
anywhere closes the stats. A confirmation, the Save as box and the `:` line ignore the
mouse: a question needs an answer.

In the editor the mouse selects. A click places the cursor at the character
under it, showing that line's markdown, and drops any selection, and a click below the last line puts the cursor at the end of
the text; a drag selects from the press to the pointer, and pulling the
pointer past the top or bottom of the window scrolls it, on its own for as
long as the pointer is held there; a double-click selects the word under
the pointer and a third click the line, and a drag after either grows the
selection by whole words or whole lines; a click with `Shift` held extends
the selection to the click, where the terminal passes a shifted click
through (most keep `Shift` for their own selection). What the mouse selects
is what `Ctrl-C`, `Ctrl-X` and typing act on, the same as a selection drawn
with `Shift` and an arrow.

While emi is holding the mouse, the terminal's own click-and-drag text
selection goes to emi instead, which in the editor is the point; in the
reader, most terminals give their own back on Shift-drag. `mouse = false` in
the config file turns mouse handling off entirely.

## Copy and paste

Copying is in-band: emi writes the clipboard through the terminal (OSC 52), so
it reaches your desktop clipboard even over ssh, and under tmux with
`set-clipboard on`. `Ctrl-C` and `Ctrl-X` in the editor copy or cut the
selection, or the line; `:copy plain` copies the rendered document as text,
`:copy ansi` with the reader's colors, and `:copy source` the raw file.

Pasting is the one thing emi runs another program for, because no terminal
escape sequence can read a clipboard back. `Ctrl-V` asks the system clipboard
through `pbpaste`, `wl-paste` or `xclip`, whichever is present, and falls
back to what emi last copied itself, so a copy made in another program is
never shadowed by a stale one from inside emi, and a terminal with no helper
still pastes emi's own copies.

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
| `theme` | `"default"` | or `"light"`, or `"minimal"` (weight and style, no color); `"catppuccin"` is `"default"` |
| `wrap` | `true` | whether a new view soft-wraps |
| `mouse` | `true` | whether emi handles the mouse |
| `files` | `false` | whether the Files panel is showing at startup |
| `outline` | `true` | whether the Headings panel is showing at startup |
| `menu` | `true` | whether the menu bar takes the top row |
| `images` | `"auto"` | `"kitty"` or `"off"`: whether pictures are drawn inline |
| `tab_width` | `4` | columns a tab is drawn across, in the editor and in code blocks |
| `root` | the first file's directory | the tree root; `~` expands |
| `[export] pdf_command` | unset | a converter template with `{html}` and `{pdf}` |
| `[keys.reader]`, `[keys.editor]` | | key = command name, for the reader and the editor |

[CONFIG_EXAMPLES.md](CONFIG_EXAMPLES.md) has the precedence rules, the
keybinding syntax and worked examples.

### Sessions

`:save-session` writes `session.toml` beside the config file: the open files,
every view, the window layout as fractions of the screen, and each view's
scroll and cursor. `emi` with no file restores it, reporting any file that
has gone missing; with none of them left it starts a new file.
`:clear-session` deletes it.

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
- **Images.** As `[image: alt]` placeholders; `Alt-I` reveals the target.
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

**Keys.** emi asks the terminal for the kitty keyboard protocol at startup
when the terminal says it has it (kitty, Ghostty, WezTerm, foot). Under it
every modified key arrives unambiguously: `Shift-F3`, `Shift-Tab`, `Alt`
chords and a lone `Esc`. Elsewhere most of the keymap still works, but a
terminal's own encoding of `Shift-F3` is the same bytes as a cursor-position
report and never reaches emi; `:find-previous` is the fallback there.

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
of decisions.

Two things the gate cannot see. `tests/corpus.rs`, ignored by default, runs
every pure stage over a directory of real markdown files:
`EMI_CORPUS=<dir> cargo test --release --test corpus -- --ignored --nocapture`.
And `tools/pty_screen.py` drives the binary in a pty and prints the screen
it drew, reconstructed with the `pyte` emulator: `tools/pty_screen.py
target/release/emi notes.md "D,j,Enter" 80x24`. It is how every defect the
goldens had frozen in as correct was found.

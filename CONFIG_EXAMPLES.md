# emi configuration

emi reads `$XDG_CONFIG_HOME/emi/config.toml`, falling back to
`~/.config/emi/config.toml`, and writes its session beside it as
`session.toml`. One path on every platform.

A missing config file is not an error - emi runs on its defaults. A file that
exists and cannot be used *is* one, and the message names the file and the key
so it can be fixed, because a typo that silently falls back to the default
looks exactly like having set the value.

## Every setting

```toml
theme     = "default"  # default, light or minimal
wrap      = true       # whether a newly opened view soft-wraps; Alt-W still toggles one
mouse     = true       # wheel scrolls, click focuses a window or picks a tab, drag selects in the editor
spell     = true       # misspelled prose shows up in the problems list (Ctrl-D)
images    = "auto"     # draw pictures inline in a kitty-graphics terminal; "kitty" or "off"
tab_width = 4          # cells a tab character is drawn across in the editor
root      = "/home/shawn/notes"   # where the browser and picker start; "~/notes" works too
```

Every key is optional. `root` defaults to the directory of the first file
opened; the rest default to the values above.

`mouse = false` is worth knowing about: while emi is holding the mouse, the
terminal's own click-and-drag text selection goes to emi instead. In the
editor that is the point - a drag selects, and `Ctrl-C` copies it - but in
the reader there is nothing to select, and anyone who wants the terminal's
own selection over the rendered page can have it back: most terminals still
give it on Shift-drag, and `mouse = false` gives it always. `:copy
plain|ansi|source` never needed the mouse either way.

Precedence, for the one setting that has more than one source: the theme is
the `--theme` flag, then this file, then `default`. A flag has to win or it
is not a flag. `catppuccin` is another word for `default`, on the command
line and in the file alike.

## Export

```toml
[export]
pdf_command = "weasyprint --base-url . {html} {pdf}"
```

`:export-html` writes `notes.html` beside `notes.md`, styles included, and
overwrites it without asking. `:export-pdf` writes that HTML to a temp file
and hands it to the first converter it finds on `PATH`, trying `weasyprint`,
then a headless `chromium` (under any of its packaged names), then
`wkhtmltopdf`, then `pandoc`. With none of them installed emi keeps the HTML
it made, as `notes.html`, and says which four it looked for.

`pdf_command` replaces that probe entirely. The first word is the program and
the rest are its arguments; `{html}` and `{pdf}` stand in for the two paths
and may sit inside a longer argument, as `--print-to-pdf={pdf}` does. The
template is split on whitespace and nothing else, so a path with a space in
it belongs in a placeholder rather than written out. A `pdf_command` that is
not installed is an error rather than a reason to fall back: setting it was
the act of choosing.

The exported page carries the theme you are reading in, so a dark theme
exports a dark page. `theme = "light"` is the one to export from for paper.

## Spelling

```toml
spell         = true
spell_command = "hunspell -d en_GB -l"
```

`D` lists misspelled words among the problems, found by the first checker on
`PATH`: `hunspell -l`, then `aspell list`. Each reads words on stdin, one per
line, and prints the ones it does not know, which is the whole contract;
`spell_command` names any program that keeps it, split on whitespace like
`pdf_command`, and like `pdf_command` one that is not installed is an error
rather than a reason to fall back. The usual reason to set it is a
dictionary: `hunspell -l` uses the locale's, and `-d en_GB` picks another.

Your own words go in `words` beside this file, one per line, blank lines
and `#` comments ignored. `a` on a spelling problem in the `D` list appends
the word. A lowercase entry also covers the capitalized form that starts a
sentence.

`spell = false` turns the pass off entirely; nothing is spawned.

## Pictures

```toml
images = "auto"
```

`auto` draws pictures inline when the environment says the terminal speaks
the kitty graphics protocol (kitty, Ghostty, WezTerm, Konsole) and not under
tmux. `kitty` draws regardless, for a terminal the environment does not name
or a tmux with pass-through configured. `off` keeps the `[image: alt]`
placeholders everywhere.

## Keybindings

Two tables, by where the key is pressed. `[keys.reader]` is consulted over
the rendered document; `[keys.editor]` while the editor is up. The same key
can mean one thing in each, which is the point of having both. (`[keys.normal]`
and `[keys.insert]`, the names from before milestone 9, still load.)

Each entry maps **a key** to **a command name**. The names are the command
table's own - the same spellings the `:` line and the palette use - so one
spelling works in all three places. A binding is checked before every
built-in key, so one can put a command on a letter in the reader, which emi
itself never does.

```toml
[keys.reader]
f5        = "stats"           # a function key for a command that has none
"ctrl-h"  = "footnote-jump"
s         = "stats"           # a letter works here: the reader takes no typing
"alt-r"   = "toggle-wrap"

[keys.editor]
"ctrl-u"  = "undo"            # beside Ctrl-Z, for a hand that remembers nano
f8        = "delete-line"
```

### Writing a key

| Written | Means |
| --- | --- |
| `j`, `Z`, `7` | that one character, case significant |
| `space`, `enter`, `esc`, `tab`, `backtab`, `backspace`, `delete`, `insert` | a named key |
| `home`, `end`, `pgup`, `pgdn`, `up`, `down`, `left`, `right` | a cursor key |
| `f1` .. `f12` | a function key |
| `ctrl-s`, `alt-x`, `shift-tab` | a chord, modifiers first |

Separators are ignored and the words are case-insensitive, so `ctrl-s`,
`ctrl_s`, `CTRL-S` and `ctrls` are one key. A single character is the
exception: `j` and `J` are different keys, and `shift-j` is another way of
writing `J`. A key name TOML would read as something else needs quoting -
hence `"ctrl-u"` rather than `ctrl-u`.

One key per entry. There are no multi-key sequences: a key name is one key,
with or without modifiers.

### Command names

Any name from the command table. `F1` or `Ctrl-P` opens the palette,
which lists all of them with their descriptions and their keys:

```
save            save-all          quit               quit-force
copy-plain      copy-ansi         copy-source        export-html
export-pdf      next-view         previous-view      split-below
split-right     close-window      keep-only          next-window
previous-window equalize          taller             shorter
wider           narrower          scroll-down        scroll-up
page-down       page-up           top                bottom
toggle-wrap     toggle-frontmatter                   outline
next-heading    previous-heading  footnote-jump      image-path
search          find-next         find-previous      stats
diagnostics     links             replace            toggle-task
picker          browser           cross-file-search  edit
read            undo              redo               paste
copy            cut               select-all         delete-line
theme-default   theme-light       theme-minimal      save-session
clear-session
```

A name that is not one of these is rejected at startup:

```
emi: keys.reader: "f5" is not usable - "down" is not a command
```

Reported rather than ignored, because the alternative is a key that loads
cleanly and then does nothing when it is pressed. A key name that does not
parse is reported the same way.

## Sessions

`:save-session` records the open files, the window layout, and each view's
cursor, scroll and wrap state. `emi` with no arguments reopens it;
`:clear-session` forgets it. With nothing saved, bare `emi` prints its usage.

The file is written beside the config and is meant to be readable:

```toml
files = [
    "/home/shawn/notes/alpha.md",
    "/home/shawn/notes/beta.md",
]
active = 1

[[views]]
file = 0
line = 1
col = 0
scroll = 0
x_scroll = 0
wrap = true

[[views]]
file = 1
line = 4
col = 0
scroll = 0
x_scroll = 0
wrap = true

[[windows]]
view = 0
x = 0.0
y = 0.0
width = 0.5
height = 1.0

[[windows]]
view = 1
x = 0.5
y = 0.0
width = 0.5
height = 1.0
```

`files` holds absolute paths, so a session restores the same files whatever
directory emi is started from. `views` has one entry per view - including the
ones held only as tabs - and `line` is 1-based. `windows` has one entry per
*visible* window, as fractions of the screen rather than cell counts, so a
session saved on a wide terminal reopens sensibly on a narrow one.

A file that has moved since the session was saved is named on the status line
and the rest still opens. A session file that is corrupt is an error naming
the file: losing a session quietly is worse than saying so and letting it be
deleted.

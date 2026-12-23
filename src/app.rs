//! The application shell: argument handling, the multi-buffer workspace, and
//! the event loop that owns the terminal.
//!
//! A [`Buffer`] is a file plus its parsed render. A [`View`] is
//! a pane onto one buffer with its own scroll, wrap, collapse and search state.
//! Milestone 3 opens one view per buffer (tabs); the window tree that adds
//! splits sits on top of the same view state.

pub mod panel;

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyModifiers,
    KeyboardEnhancementFlags, MouseButton, MouseEvent, MouseEventKind, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;

use self::panel::{Files, Focus, Panel};
use crate::command::{Command, Outcome};
use crate::core::clipboard;
use crate::core::config;
use crate::core::config::{Config, Session, SessionView, SessionWindow, ThemeName};
use crate::core::edit::{self, Cursor, History};
use crate::core::export;
use crate::core::files;
use crate::core::images::{self, ImageStore};
use crate::core::layout::{ImagePlan, Layout, LayoutRow, Placement};
use crate::core::line::Line;
use crate::core::links::{self, Resolution};
use crate::core::lists;
use crate::core::live::Live;
use crate::core::md;
use crate::core::model::{LinkEntry, RenderedDoc, Role};
use crate::core::render_out;
use crate::core::replace::{self, Occurrence};
use crate::core::search::{Pattern, SearchMatch};
use crate::core::stats::{self, ReadingStats};
use crate::core::tree;
use crate::ui::kitty::{self, Placed};
use crate::ui::{
    self, EditStatus, Theme, ansi_document, detect_depth, paint, paint_help, paint_list_overlay,
    paint_outline, paint_picker, paint_prompt, paint_stats, paint_tabs,
};
use crate::window::{Direction, Side, Window};

/// What the program should do, derived from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgsAction {
    Version,
    Usage,
    /// No paths given: restore the saved session instead of showing usage.
    /// No file named: the saved session, or a new file when there is none.
    Restore {
        theme: Option<ThemeName>,
    },
    /// `theme` is `Some` only when `--theme` was actually passed, so the
    /// config file has its say when it was not.
    Open {
        paths: Vec<PathBuf>,
        theme: Option<ThemeName>,
    },
}

pub fn resolve_args(args: &[String]) -> ArgsAction {
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut theme: Option<ThemeName> = None;
    let mut index = 0usize;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--version" || arg == "-V" {
            return ArgsAction::Version;
        }
        if let Some(value) = arg.strip_prefix("--theme=") {
            match ThemeName::parse(value) {
                Some(parsed) => theme = Some(parsed),
                None => return ArgsAction::Usage,
            }
        } else if arg == "--theme" {
            match args
                .get(index + 1)
                .and_then(|value| ThemeName::parse(value))
            {
                Some(parsed) => {
                    theme = Some(parsed);
                    index += 1;
                }
                None => return ArgsAction::Usage,
            }
        } else if arg.starts_with('-') && arg.len() > 1 {
            return ArgsAction::Usage;
        } else {
            paths.push(PathBuf::from(arg));
        }
        index += 1;
    }
    if paths.is_empty() {
        return ArgsAction::Restore { theme };
    }
    ArgsAction::Open { paths, theme }
}

/// The key tables, as `--help` prints them and as `Ctrl-?` shows them:
/// four pages of keys, by hand, and a page of the `:` commands that have
/// no chord, from the command table. One row, one meaning.
const HELP_PAGES: &[(&str, &[(&str, &str)])] = &[
    (
        "Everywhere",
        &[
            ("Ctrl-Q", "quit, asking about unsaved changes"),
            ("Ctrl-S, F12", "save, save as"),
            ("F1, Ctrl-?", "this help (Ctrl-/ is the same chord)"),
            (":", "command line, from the reader"),
            ("Esc", "close whatever is open"),
            ("Ctrl-N", "new file"),
            ("Ctrl-O", "open a file by name"),
            ("Alt-B, Ctrl-T", "show or hide Files, Headings"),
            ("Alt-P", "trade their sides"),
            ("Ctrl-G", "search every file"),
            ("Ctrl-R", "find and replace"),
            ("Ctrl-PgDn, Ctrl-PgUp", "next, previous tab"),
            ("Alt-1 .. Alt-9", "that tab"),
            ("Ctrl-W", "close the window"),
            ("Alt-S, Alt-R", "split below, split to the right"),
            (
                "F10, Alt-F .. Alt-H",
                "the menus: File Edit View Go Window Help",
            ),
            ("Alt-Shift + an arrow", "move the window's edge that way"),
            ("Alt-O", "close every other window"),
            ("Alt-0", "every window the same size"),
            ("F4", "reading statistics"),
            ("F7, F8", "export as HTML, as PDF"),
            ("F9", "save the session"),
            ("Alt-T", "the next theme"),
            ("Alt-C", "copy the raw source"),
            ("Alt-J", "between a footnote and its definition"),
        ],
    ),
    (
        "Reading",
        &[
            ("Up, Down", "scroll a line"),
            ("PgUp, PgDn", "scroll a page"),
            ("Home, End", "top, bottom"),
            ("Left, Right", "pan a wide row"),
            ("Tab, Shift-Tab", "next, previous window or panel"),
            ("Enter, F2, Ctrl-E", "edit at this line"),
            ("Ctrl-F", "find"),
            ("F3, Shift-F3", "next, previous match"),
            ("Ctrl-L", "links"),
            ("Ctrl-Up, Ctrl-Down", "previous, next heading"),
            ("Alt-Z", "wrap on or off"),
            ("Alt-M", "frontmatter shown or hidden"),
            ("Alt-I", "image path"),
            ("Space", "tick the first checkbox in view"),
            ("Ctrl-C", "copy the rendered view as text"),
        ],
    ),
    (
        "Editing",
        &[
            ("typing", "inserts, replacing the selection"),
            ("Enter", "break the line; in a list, the next item"),
            ("Tab", "insert a tab"),
            ("Shift-Tab", "the previous window or panel"),
            (
                "Backspace, Delete",
                "delete before, under the cursor, or the selection",
            ),
            ("arrows", "move"),
            ("Ctrl-Shift-Left, -Right", "select by word"),
            ("Home, End", "start, end of the line"),
            ("Ctrl-Home, Ctrl-End", "start, end of the file"),
            ("PgUp, PgDn", "move a page"),
            ("Shift + a movement", "select from where the cursor was"),
            ("drag", "select"),
            ("double-click", "select the word"),
            ("triple-click", "select the line"),
            ("Ctrl-A", "select all"),
            ("Ctrl-C, Ctrl-X", "copy, cut the selection, or the line"),
            ("Ctrl-V", "paste, replacing the selection"),
            ("Ctrl-K", "delete the line"),
            ("Ctrl-Z, Ctrl-Y", "undo, redo"),
            ("Ctrl-F", "find in the source"),
            ("Esc, F2, Ctrl-E", "back to the reader"),
        ],
    ),
    (
        "Files",
        &[
            ("Up, Down", "move"),
            ("Right, Left", "open, close a folder"),
            ("Left on the first row", "up a folder"),
            ("a letter", "the next name that starts with it"),
            ("Enter", "open the file, or open or close the folder"),
            ("Alt-R, Alt-S", "open it to the right, below"),
            ("Ctrl-N, Alt-N", "new file, new folder"),
            ("F2", "rename"),
            ("Ctrl-X, Ctrl-C, Ctrl-V", "cut, copy, paste a file"),
            ("Delete", "move it to the trash"),
            ("right-click, Shift-F10", "all of these in a menu"),
            ("Esc", "back to the document"),
        ],
    ),
];

/// One row of a menu: a command under the short name people look for, or a
/// rule between two groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuItem {
    /// The command's table name, and what the menu calls it. Not the table's
    /// description: that is a sentence, for the help, and a menu of
    /// sentences is what milestone 20 took out. A `…` marks an item that
    /// asks for something before it does anything.
    Run(&'static str, &'static str),
    Rule,
}

use MenuItem::{Rule, Run};

/// The menus: a title, the letter that opens it with `Alt`, and its items.
pub const MENUS: &[(&str, char, &[MenuItem])] = &[
    (
        "File",
        'f',
        &[
            Run("new", "New"),
            Run("picker", "Open…"),
            Rule,
            Run("save", "Save"),
            Run("save-as", "Save as…"),
            Run("save-all", "Save all"),
            Rule,
            Run("export-html", "Export as HTML"),
            Run("export-pdf", "Export as PDF"),
            Rule,
            Run("save-session", "Save session"),
            Run("clear-session", "Clear session"),
            Rule,
            Run("close-window", "Close"),
            Run("quit", "Quit"),
        ],
    ),
    (
        "Edit",
        'e',
        &[
            Run("edit", "Edit source"),
            Rule,
            Run("undo", "Undo"),
            Run("redo", "Redo"),
            Rule,
            Run("cut", "Cut"),
            Run("copy", "Copy"),
            Run("paste", "Paste"),
            Rule,
            Run("select-all", "Select all"),
            Run("delete-line", "Delete line"),
            Rule,
            Run("search", "Find…"),
            Run("find-next", "Find next"),
            Run("find-previous", "Find previous"),
            Run("replace", "Replace…"),
            Run("cross-file-search", "Find in files…"),
        ],
    ),
    (
        "View",
        'v',
        &[
            Run("toggle-wrap", "Soft wrap"),
            Run("toggle-frontmatter", "Frontmatter"),
            Rule,
            Run("files", "Files"),
            Run("outline", "Headings"),
            Run("swap-panels", "Swap sides"),
            Rule,
            Run("links", "Links…"),
            Run("stats", "Statistics"),
            Run("image-path", "Image path"),
            Rule,
            Run("theme-next", "Next theme"),
        ],
    ),
    (
        "Go",
        'g',
        &[
            Run("next-heading", "Next heading"),
            Run("previous-heading", "Previous heading"),
            Run("footnote-jump", "Footnote"),
            Rule,
            Run("top", "Top"),
            Run("bottom", "Bottom"),
            Rule,
            Run("next-view", "Next tab"),
            Run("previous-view", "Previous tab"),
        ],
    ),
    (
        "Window",
        'w',
        &[
            Run("split-below", "Split below"),
            Run("split-right", "Split right"),
            Rule,
            Run("next-window", "Next window"),
            Run("previous-window", "Previous window"),
            Rule,
            Run("resize-left", "Resize left"),
            Run("resize-right", "Resize right"),
            Run("resize-up", "Resize up"),
            Run("resize-down", "Resize down"),
            Run("equalize", "Equal sizes"),
            Rule,
            Run("keep-only", "Only this window"),
            Run("close-window", "Close"),
        ],
    ),
    ("Help", 'h', &[Run("help", "Keyboard help")]),
];

/// The menu titles, for the bar.
pub fn menu_titles() -> Vec<&'static str> {
    MENUS.iter().map(|(title, _, _)| *title).collect()
}

/// A menu's rows for the painters: each item's label, with its command's
/// key from the table, and the rules.
pub fn menu_rows(index: usize) -> Vec<ui::MenuRow> {
    let Some((_, _, items)) = MENUS.get(index) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| match item {
            Run(name, label) => ui::MenuRow::Item {
                label,
                keys: Command::parse(name).map_or("", |command| command.spec().keys),
                check: None,
            },
            Rule => ui::MenuRow::Rule,
        })
        .collect()
}

/// The command a row of a menu runs; a rule runs nothing.
fn menu_command(index: usize, row: usize) -> Option<Command> {
    match MENUS.get(index)?.2.get(row)? {
        Run(name, _) => Command::parse(name),
        Rule => None,
    }
}

/// The item one step down (`forward`) or up from `row`, over any rule,
/// going round at the ends when `wrap` says so and staying put when not.
/// A menu neither starts nor ends with a rule, which a test holds.
fn menu_step(index: usize, row: usize, forward: bool, wrap: bool) -> usize {
    let items = MENUS[index].2;
    let last = items.len() - 1;
    let mut next = row;
    loop {
        next = match (forward, next) {
            (true, n) if n == last => {
                if !wrap {
                    return row;
                }
                0
            }
            (true, n) => n + 1,
            (false, 0) => {
                if !wrap {
                    return row;
                }
                last
            }
            (false, n) => n - 1,
        };
        if items[next] != Rule {
            return next;
        }
    }
}

/// An open menu: which, and which row is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuState {
    pub index: usize,
    pub selection: usize,
}

/// The command-line spellings that are not command names.
const HELP_COMMAND_ALIASES: &[(&str, &str)] = &[
    (":w", "write this file"),
    (":wall", "write every changed file"),
    (":q", "quit, asking about unsaved changes"),
    (":q!", "quit without writing"),
];

/// The help, page by page: the hand-written pages and the Commands
/// page, which lists every command the table holds with no chord, so a
/// command added there is in the help without anyone remembering.
pub fn help_pages() -> Vec<ui::HelpPage> {
    let mut pages: Vec<ui::HelpPage> = HELP_PAGES
        .iter()
        .map(|(title, rows)| ui::HelpPage {
            title: (*title).to_string(),
            rows: rows
                .iter()
                .map(|(key, does)| ((*key).to_string(), (*does).to_string()))
                .collect(),
        })
        .collect();
    let mut rows: Vec<(String, String)> = HELP_COMMAND_ALIASES
        .iter()
        .map(|(name, does)| ((*name).to_string(), (*does).to_string()))
        .collect();
    rows.extend(
        Command::table()
            .iter()
            // The aliases above cover these two.
            .filter(|spec| spec.keys.is_empty() && !matches!(spec.name, "save-all"))
            .map(|spec| (format!(":{}", spec.name), spec.description.to_string())),
    );
    pages.push(ui::HelpPage {
        title: "Commands".to_string(),
        rows,
    });
    pages
}

/// The help as text, for `--help`: one heading per page, the same two
/// columns the window paints.
pub fn keys_help() -> String {
    let mut out = String::new();
    for page in help_pages() {
        out.push_str(&page.title);
        out.push('\n');
        for line in page.lines() {
            out.push_str("  ");
            out.push_str(&line);
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

pub fn usage() -> String {
    format!(
        "\
emi - read and write markdown in the terminal

Usage: emi [--theme <name>] [file.md ...]

A file that is not there is started, and made when it is saved. With no
file, emi starts a new one, or reopens the session saved by
`:save-session` - the same files, windows and cursors - if there is one.

Options:
  -V, --version           print the version
      --theme <name>      default, light or minimal; the config file's
                          value otherwise ($XDG_CONFIG_HOME/emi/config.toml,
                          falling back to ~/.config/emi/config.toml)

{}",
        keys_help()
    )
}

/// The in-file search state.
#[derive(Debug, Clone, Default)]
pub struct SearchState {
    pub open: bool,
    pub query: String,
    /// The query compiled, or `None` while it is empty. The painter matches
    /// each drawn row against this rather than re-reading `query`.
    pub pattern: Option<Pattern>,
    /// Matches against the stored source bytes, in document order.
    pub matches: Vec<SearchMatch>,
    /// Index of the current match in `matches`.
    pub cursor: usize,
}

/// The fuzzy file picker overlay: the query plus the tree's markdown files,
/// filtered best-first.
#[derive(Debug, Clone)]
pub struct PickerState {
    pub query: String,
    /// Every markdown file under the tree root, in scan order.
    pub all: Vec<PathBuf>,
    /// Files matching `query`, best-first.
    pub results: Vec<PathBuf>,
    pub selection: usize,
}

/// Where a followed link should open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitMode {
    /// In the focused window; the previous file stays open as a tab.
    SameView,
    /// In a new pane split off the focused window.
    Split(Direction),
}

/// The cross-file search overlay: the query, its hits, and the selected one.
#[derive(Debug, Clone)]
pub struct FileSearchState {
    pub query: String,
    pub hits: Vec<files::FileHit>,
    pub selection: usize,
}

/// Which row of the replace form has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceField {
    Find,
    Replace,
    List,
}

/// One occurrence of the find text in a specific open buffer, with a preview
/// snippet, and whether the user has ticked it for replacement.
#[derive(Debug, Clone)]
pub struct ReplaceHit {
    pub buffer: usize,
    pub occurrence: Occurrence,
    pub snippet: String,
    pub checked: bool,
}

/// The find-and-replace-all overlay: a two-field form plus the ticked list of
/// occurrences gathered from the session's open files.
#[derive(Debug, Clone)]
pub struct ReplaceState {
    pub find: String,
    pub replace: String,
    pub field: ReplaceField,
    pub hits: Vec<ReplaceHit>,
    pub selection: usize,
}

/// A pending "create this missing file?" confirmation: the path to create and
/// where to open it once created.
#[derive(Debug, Clone)]
pub struct PendingCreate {
    pub path: PathBuf,
    pub mode: SplitMode,
}

/// The Save As box: which buffer, the path being typed, and the question
/// when that path is taken.
#[derive(Debug, Clone)]
pub struct SaveAs {
    pub buffer: usize,
    pub line: Line,
    /// The existing file `Enter` would replace, once it has been pressed.
    pub replacing: Option<PathBuf>,
    /// Whether a quit is waiting on this name: "save all and quit" with a
    /// new file among the unsaved ones.
    pub quitting: bool,
}

/// Whether a view is being read or edited.
///
/// The mode is per view, not per buffer: a buffer open in two windows gives
/// each window its own cursor and mode, the way panes in a normal editor do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// The rendered markdown document.
    #[default]
    Reading,
    /// The document with a cursor in it, whose line is shown as it was typed
    /// and the rest rendered. One state: typing inserts, and a
    /// selection is an anchor the cursor has moved away from with Shift.
    Edit,
}

impl Mode {
    /// The name shown in the editor status line.
    pub fn label(self) -> &'static str {
        match self {
            Mode::Reading => "READ",
            Mode::Edit => "EDIT",
        }
    }

    /// Whether this mode is the editor rather than the reader.
    pub fn is_edit(self) -> bool {
        !matches!(self, Mode::Reading)
    }
}

/// A file loaded into the workspace: its path, canonical identity, raw text,
/// parsed render. Viewing state lives on [`View`].
pub struct Buffer {
    pub path: PathBuf,
    /// Canonical path used to detect that a file is already open. Empty for
    /// a new file, which is not on disk and is nobody else's.
    pub key: PathBuf,
    /// Whether the file has been given its name. False for one started with
    /// `new` until its first save: `path` is then only where it would go,
    /// and nothing may be written there without asking.
    pub named: bool,
    /// Whether it has a name and nothing is there yet: one the command line
    /// named, until its first save.
    pub fresh: bool,
    pub text: String,
    pub doc: RenderedDoc,
    /// The text as it was last read from or written to disk. The buffer is
    /// modified exactly when `text` differs from this, which is a fact about
    /// the bytes rather than a counter that undo could get wrong.
    pub saved: String,
    /// Set once an edit touches the buffer, cleared by a save. The rendered
    /// view is always derived from `text`, never from disk, so this is the
    /// only record that the two have diverged.
    pub modified: bool,
    /// Per-buffer undo history. It lives on the buffer rather than the view
    /// because the edits it records are the buffer's, and two windows on one
    /// file share them.
    pub history: History,
    /// The tree an embed's bare name is searched in.
    root: PathBuf,
    /// Set by an edit: `doc` and every reader layout on this
    /// buffer describe an older `text`. Cleared by `App::freshen`, which is
    /// called when something is about to read them.
    ///
    /// The editor shows the rendered document around the cursor's line, so
    /// this lasts from a keystroke to the frame after it - except in a very
    /// long file, where rendering for every character would be felt, and it
    /// lasts until the cursor leaves the line or a reader view, an overlay
    /// or a copy is about to look.
    pub stale: bool,
}

/// The embed context for one file in one tree.
fn embeds_for(path: &Path, root: &Path) -> md::Embeds {
    md::Embeds {
        current: path.to_path_buf(),
        root: root.to_path_buf(),
    }
}

/// The folder a file is in, or would be, as it really is. `None` when there
/// is no such folder, or the path is a folder's own.
fn real_folder(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().to_string_lossy().ends_with('/') {
        return None;
    }
    let folder = path.parent()?;
    let folder = if folder.as_os_str().is_empty() {
        Path::new(".")
    } else {
        folder
    };
    std::fs::canonicalize(folder)
        .ok()
        .filter(|path| path.is_dir())
}

/// What tells one file from another: its real path, or for one that is not
/// there, the name it would have in its real folder.
fn file_key(path: &Path) -> PathBuf {
    let there = std::fs::canonicalize(path).ok();
    let named = || Some(real_folder(path)?.join(path.file_name()?));
    there.or_else(named).unwrap_or_else(|| path.to_path_buf())
}

/// A file's text. What is not text is said to be just that, on its first few
/// bytes, rather than after reading a film into memory.
fn read_text(path: &Path) -> Result<String, String> {
    let failed = |err: io::Error| match err.kind() {
        io::ErrorKind::InvalidData => format!("{} is not a text file", file_name(path)),
        _ => format!("cannot read {}: {err}", path.display()),
    };
    let mut file = std::fs::File::open(path).map_err(failed)?;
    let mut start = Vec::new();
    io::Read::read_to_end(&mut io::Read::take(&mut file, 4096), &mut start).map_err(failed)?;
    if start.contains(&0) {
        return Err(failed(io::ErrorKind::InvalidData.into()));
    }
    io::Read::read_to_end(&mut file, &mut start).map_err(failed)?;
    String::from_utf8(start).map_err(|_| failed(io::ErrorKind::InvalidData.into()))
}

/// Write a file that is not there, and never over one that is.
fn write_new(path: &Path, text: &str) -> io::Result<()> {
    let mut file = std::fs::File::create_new(path)?;
    io::Write::write_all(&mut file, text.as_bytes()).inspect_err(|_| {
        // A disk that filled up; half a file would be in the next try's way.
        let _ = std::fs::remove_file(path);
    })
}

impl Buffer {
    /// Open `path` with the tree root an embed's bare name is searched in.
    ///
    /// The root is stored rather than passed in again at every re-render,
    /// because a reload has to resolve embeds the same way the first render
    /// did or the page would change for a reason the file does not explain.
    pub fn open_in(path: &Path, root: &Path) -> Result<Self, String> {
        let text = read_text(path)?;
        let doc = md::render_in(&text, Some(embeds_for(path, root)));
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        Ok(Self {
            path: path.to_path_buf(),
            root: root.to_path_buf(),
            key,
            named: true,
            fresh: false,
            stale: false,
            saved: text.clone(),
            text,
            doc,
            modified: false,
            history: History::new(),
        })
    }

    /// Open `path`, or start it when nothing is there: an empty file with that
    /// name, which its first save makes.
    fn open_or_start(path: &Path, root: &Path) -> Result<Self, String> {
        let missing =
            std::fs::symlink_metadata(path).is_err_and(|err| err.kind() == io::ErrorKind::NotFound);
        if !missing {
            return Self::open_in(path, root);
        }
        if real_folder(path).is_none() {
            return Err(format!("cannot start {}: no such folder", path.display()));
        }
        let mut buffer = Self::unnamed(path.to_path_buf(), root);
        buffer.key = file_key(path);
        (buffer.named, buffer.fresh) = (true, true);
        Ok(buffer)
    }

    /// An empty file that is not on disk, to be called `path` unless its
    /// first save says otherwise.
    fn unnamed(path: PathBuf, root: &Path) -> Self {
        Self {
            doc: md::render_in("", Some(embeds_for(&path, root))),
            path,
            root: root.to_path_buf(),
            key: PathBuf::new(),
            named: false,
            fresh: false,
            stale: false,
            saved: String::new(),
            text: String::new(),
            modified: false,
            history: History::new(),
        }
    }

    /// Open `path` with its own directory as the root.
    pub fn open(path: &Path) -> Result<Self, String> {
        let root = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        Self::open_in(path, &root)
    }

    fn embeds(&self) -> md::Embeds {
        embeds_for(&self.path, &self.root)
    }

    /// Re-read the file from disk and re-render it, keeping the path identity.
    pub fn reload(&mut self) -> Result<(), String> {
        let text = std::fs::read_to_string(&self.path)
            .map_err(|err| format!("cannot read {}: {err}", self.path.display()))?;
        self.doc = md::render_in(&text, Some(self.embeds()));
        self.text = text.clone();
        self.saved = text;
        self.modified = false;
        Ok(())
    }

    /// Re-mark the buffer from its bytes: modified exactly when the in-memory
    /// text has drifted from what is on disk.
    pub fn sync_modified(&mut self) {
        self.modified = self.text != self.saved;
    }
}

/// A pane onto a buffer: its viewport, wrapping and collapse choices, and
/// search state. The [`Layout`] is the buffer's render laid out at this view's
/// width; [`View::live`] is what the editor shows of it.
pub struct View {
    pub buffer: usize,
    pub scroll: usize,
    pub x_scroll: usize,
    pub wrap: bool,
    pub frontmatter_collapsed: bool,
    pub search: SearchState,
    pub layout: Layout,
    /// The document as the editor shows it: rendered, but for the cursor's
    /// line. `None` until the editor has been opened; [`App::sync_live`]
    /// brings it up to date before anything reads it.
    pub live: Option<Live>,
    /// Columns a tab is drawn across. Display only; the
    /// buffer's characters and every cursor position are unaffected.
    pub tab_width: usize,
    /// Editing mode of this view. `Normal` is the rendered reader.
    pub mode: Mode,
    /// The editing cursor: a 0-based line and char column in the source.
    pub cursor: Cursor,
    /// The screen column vertical motion is aiming for, so moving down past
    /// a short line and back up returns to where the cursor started. `None`
    /// once anything else has moved the cursor: it aims from there.
    pub goal_col: Option<usize>,
    /// Where a selection started: set by the first Shift-movement, dropped
    /// by a movement without Shift. The selection runs from here to the
    /// cursor.
    pub anchor: Option<Cursor>,
    layout_width: usize,
    /// The content width of the pane, whichever of the two it shows.
    pane_width: usize,
    /// Whether `layout` was built with an image plan. A view is born
    /// without one, because the terminal's cell size is not known until the
    /// first frame, and is rebuilt once it is.
    images_planned: bool,
}

impl View {
    fn new(buffer: usize, doc: &RenderedDoc, width: usize, tab_width: usize) -> Self {
        let width = width.max(1);
        Self {
            buffer,
            scroll: 0,
            x_scroll: 0,
            wrap: true,
            frontmatter_collapsed: false,
            search: SearchState::default(),
            layout: Layout::build(doc, width, true, false, tab_width),
            live: None,
            tab_width,
            mode: Mode::Reading,
            cursor: Cursor::default(),
            goal_col: None,
            anchor: None,
            layout_width: width,
            pane_width: width,
            images_planned: false,
        }
    }

    /// Rebuild the layout for a new content width, if it changed.
    fn relayout(&mut self, doc: &RenderedDoc, width: usize, plan: Option<&ImagePlan>) {
        let width = width.max(1);
        self.layout_width = width;
        self.images_planned = plan.is_some();
        self.layout = Layout::build_with_images(
            doc,
            width,
            self.wrap,
            self.frontmatter_collapsed,
            self.tab_width,
            plan,
        );
    }

    /// Drop the cached layout so the next relayout rebuilds at the new width.
    fn invalidate_layout(&mut self) {
        self.layout_width = 0;
    }

    /// The content width of the pane this view was last laid out for.
    pub fn pane_width(&self) -> usize {
        self.pane_width
    }

    /// The rows this view paints from `from` on: the rendered document while
    /// reading, the document being edited while editing.
    ///
    /// A method rather than a condition inside the draw closure because the
    /// closure is not reachable from a test, and the condition there was
    /// wrong for a whole milestone: `mode != Mode::Normal` is true in
    /// `Reading` too, so the reader painted source and the editor painted the
    /// render.
    pub fn pane_rows(&self, from: usize, count: usize) -> Vec<LayoutRow> {
        match &self.live {
            Some(live) if self.mode.is_edit() => live.rows(from, count),
            _ => {
                let rows = self.layout.rows.iter();
                rows.skip(from).take(count).cloned().collect()
            }
        }
    }

    /// How many rows there are to scroll over.
    fn row_count(&self) -> usize {
        match &self.live {
            Some(live) if self.mode.is_edit() => live.row_count(),
            _ => self.layout.rows.len(),
        }
    }
}

/// The screen a session's window fractions are scaled against, and the width
/// a view is first laid out at.
///
/// Neither number reaches the screen: the event loop relayouts every visible
/// window to its real size on the first frame. They only have to be large
/// enough that the fractions a session stores do not round two adjacent
/// windows onto the same cell.
const NOMINAL_WIDTH: u16 = 80;

/// The lines past which the page is not rendered again for every character
/// typed, only when the cursor leaves its line.
const LONG_FILE: usize = 4000;
const NOMINAL_HEIGHT: u16 = 24;

/// The full reader state: open buffers, the views onto them, the window tree
/// arranging those views, and the focused view. Views that are not currently a
/// leaf of the tree are held as tabs (the tab bar lists every view); focusing
/// one raises it into the focused window. Overlays (outline, stats,
/// diagnostics) belong to the whole workspace and are drawn in the focused
/// window.
pub struct App {
    pub buffers: Vec<Buffer>,
    pub views: Vec<View>,
    /// The active (focused) view index. Always a leaf of `tree`.
    pub active: usize,
    /// How the views are arranged on screen. A one-window workspace is just
    /// `Window::Leaf(active)`.
    pub tree: Window,
    /// Set while a `Ctrl-W` window command prefix is awaiting its next key.
    pub want_window_cmd: bool,
    /// Tree root for the Files panel and the picker: the directory of the first file.
    pub root: PathBuf,
    /// The Files panel, once it has been shown.
    files: Option<Files>,
    pub files_open: bool,
    /// Whether the panels have traded sides: Files on the right.
    pub swapped: bool,
    /// The panel last used, which is the one shown where only one fits.
    front: Panel,
    /// Where what is deleted goes, and where the panels' sides are kept.
    trash: Option<PathBuf>,
    state_file: Option<PathBuf>,
    pub picker: Option<PickerState>,
    /// The cross-file search overlay.
    pub file_search: Option<FileSearchState>,
    /// The find-and-replace-all overlay.
    pub replace: Option<ReplaceState>,
    /// Whether the replace-all confirmation prompt is showing.
    pub confirm_replace: bool,
    /// The document link list overlay.
    pub links_open: bool,
    pub link_selection: usize,
    /// A pending file-creation confirmation.
    pub confirm_create: Option<PendingCreate>,
    /// The Save As box, while it is open. It has every key and the mouse.
    pub save_as: Option<SaveAs>,
    /// A pending quit confirmation: the buffers with unsaved edits are named
    /// in `quit_names`, and `quit_save_all` records whether the answer was
    /// "write and leave" rather than "leave anyway".
    pub confirm_quit: bool,
    pub quit_names: Vec<String>,
    pub quit_save_all: bool,
    /// Transient feedback shown in the focused window until the next key.
    pub status_message: Option<String>,
    /// The open menu, if one is; the bar itself is always there while
    /// `config.menu` says so.
    pub menu: Option<MenuState>,
    pub outline_open: bool,
    /// Which part of the screen has the keys: a window, or a panel. Moved
    /// with `Tab` and `Shift-Tab`.
    pub focus: Focus,
    pub outline_selection: usize,
    /// What the left button is holding between a press and its release: a
    /// split border or the text of an editor. Held across events because
    /// the pointer leaves the border's own column, or the cell it pressed,
    /// the moment it starts moving.
    pub drag: Option<Drag>,
    /// The last press: when, where, and how many presses in a row have
    /// landed on that cell, since a terminal reports presses and never
    /// counts them.
    pub last_click: Option<Click>,
    /// Which image `M` reveals next. Walking the list needs somewhere to
    /// keep its place: deriving it from the scroll position stalls on an
    /// image near the end of a document, where the pane cannot scroll far
    /// enough to put the placeholder at the top.
    pub image_reveal: usize,
    pub stats_open: bool,
    /// The help overlay, and how far it is scrolled.
    pub help_open: bool,
    /// How many rows of the key tables the help window showed in the last
    /// frame, so its scroll stops at the last page and not the last line.
    pub help_rows: usize,
    /// Which page of the help is on show.
    pub help_page: usize,
    pub help_scroll: usize,
    pub stats: ReadingStats,
    /// A command awaiting its argument line, typed after `:`.
    pub command: Option<Command>,
    /// The text typed after the `:` prefix.
    pub command_text: String,
    /// Text copied during this session, used by `p`/`P` before falling back to
    /// the system clipboard. `None` until something is copied.
    pub clipboard: Option<String>,
    /// Whether the last copy came from a linewise yank, which pastes as a
    /// whole line rather than characterwise.
    pub clipboard_linewise: bool,
    /// Content rows in the focused window as of the last frame.
    pub view_height: usize,
    /// Screen width as of the last frame, for the session's fractions.
    pub screen_width: u16,
    /// Screen height as of the last frame.
    pub screen_height: u16,
    /// The user's keybinding overrides, resolved to keys at startup.
    pub bindings: config::Resolved,
    /// The user's settings, loaded once at startup.
    pub config: Config,
    /// The resolved theme. Built once, at the terminal's color depth, so
    /// no style call has to reduce a color while painting.
    pub theme: Theme,
    /// The pictures the documents name, decoded once each. Consulted only
    /// when the terminal can draw them.
    pub images: ImageStore,
    /// Whether this terminal draws kitty graphics: the config's say, or the
    /// environment's when the config says `auto`. Decided once at startup.
    pub kitty: bool,
    /// One terminal cell in pixels as of the last frame, and zero until the
    /// terminal has said. With no pixel size there is no way to know how
    /// many rows a picture needs, and it stays a placeholder.
    pub cell_px: (u32, u32),
    /// The most rows one picture may take, from the last frame's height.
    pub image_rows_cap: usize,
    /// The placements on screen as of the last frame, so a frame that moved
    /// nothing writes nothing.
    placed: Vec<Placed>,
    /// Image ids the terminal already holds the pixels of.
    transmitted: std::collections::HashSet<u32>,
}

impl App {
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_with(path, Config::default())
    }

    /// Open `path` under an explicit keymap. The command line resolves the
    /// keymap before calling this; [`App::open`] takes the default.
    pub fn open_with(path: &Path, config: Config) -> Result<Self, String> {
        // The root is settled before the file is read, because an embed in it
        // resolves against the tree and has to use the same one every later
        // render will.
        //
        // The config's root wins over the first file's directory; that is the
        // point of having the setting.
        let root = match &config.root {
            Some(root) => std::fs::canonicalize(root).unwrap_or_else(|_| root.clone()),
            None => std::fs::canonicalize(path)
                .ok()
                .and_then(|resolved| resolved.parent().map(Path::to_path_buf))
                .or_else(|| real_folder(path))
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))),
        };
        let buffer = Buffer::open_or_start(path, &root)?;
        let mut app = Self::on(buffer, root, config);
        app.write_if_fresh();
        Ok(app)
    }

    /// A workspace on a new file, in the editor: what `emi` by itself opens.
    /// Its tree is the config's root, or the directory emi was started in.
    pub fn start_new(config: Config) -> Self {
        let root = config
            .root
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let root = std::fs::canonicalize(&root).unwrap_or(root);
        let buffer = Buffer::unnamed(free_name(&root, &[]), &root);
        let mut app = Self::on(buffer, root, config);
        app.set_mode(Mode::Edit);
        app
    }

    /// A file that is not there yet is one to write, not to read.
    fn write_if_fresh(&mut self) {
        if self.active_buffer().fresh {
            self.set_mode(Mode::Edit);
            self.status_message = Some("a new file, there once you save it".to_string());
        }
    }

    /// The workspace with one buffer in one window.
    fn on(buffer: Buffer, root: PathBuf, config: Config) -> Self {
        let view = View::new(0, &buffer.doc, 80, config.tab_width);
        let mut app = Self {
            buffers: vec![buffer],
            views: vec![view],
            active: 0,
            tree: Window::new(0),
            want_window_cmd: false,
            root,
            files: None,
            files_open: config.files,
            swapped: false,
            front: Panel::Headings,
            trash: None,
            state_file: None,
            picker: None,
            file_search: None,
            replace: None,
            confirm_replace: false,
            links_open: false,
            link_selection: 0,
            confirm_create: None,
            save_as: None,
            status_message: None,
            confirm_quit: false,
            quit_names: Vec::new(),
            quit_save_all: false,
            menu: None,
            outline_open: config.outline,
            focus: Focus::Document,
            outline_selection: 0,
            drag: None,
            last_click: None,
            image_reveal: 0,
            stats_open: false,
            help_open: false,
            help_rows: 0,
            help_page: 0,
            help_scroll: 0,
            stats: ReadingStats {
                words: 0,
                chars: 0,
                lines: 0,
                read_minutes: 0,
            },
            command: None,
            command_text: String::new(),
            clipboard: None,
            clipboard_linewise: false,
            view_height: 20,
            screen_width: 80,
            screen_height: 24,
            theme: Theme::new(config.theme, detect_depth()),
            images: ImageStore::default(),
            kitty: match config.images {
                config::Images::Off => false,
                config::Images::Kitty => true,
                config::Images::Auto => kitty::detect(|key| std::env::var(key).ok()),
            },
            cell_px: (0, 0),
            image_rows_cap: 0,
            placed: Vec::new(),
            transmitted: std::collections::HashSet::new(),
            bindings: config
                .keys
                .as_ref()
                .and_then(|bindings| config::resolve_bindings(bindings).ok())
                .unwrap_or_default(),
            config,
        };
        // `wrap` is the default for newly opened views; `Alt-Z` still
        // toggles any individual view afterwards.
        if !app.config.wrap {
            app.views[0].wrap = false;
            app.views[0].invalidate_layout();
        }
        // A test has neither: it would be the user's own.
        if !cfg!(test) {
            app.trash = tree::home_trash();
            app.state_file = config::state_path();
        }
        if let Some(path) = &app.state_file {
            app.swapped = config::load_state(path).swapped;
        }
        app.freshen_all();
        app
    }

    /// Open several files from the command line. The first must open; a later
    /// one that cannot be read is said so rather than aborting the session.
    /// One that is not there is started.
    pub fn open_many(paths: &[PathBuf]) -> Result<Self, String> {
        Self::open_many_with(paths, Config::default())
    }

    /// Open several files under an explicit keymap.
    pub fn open_many_with(paths: &[PathBuf], config: Config) -> Result<Self, String> {
        let Some(first) = paths.first() else {
            return Err("no file given".to_string());
        };
        let mut app = Self::open_with(first, config.clone())?;
        for path in paths.iter().skip(1) {
            let opened = match Buffer::open_or_start(path, &app.root) {
                Ok(buffer) if buffer.fresh && app.view_showing(path).is_none() => {
                    app.buffers.push(buffer);
                    app.show_in_new_view(app.buffers.len() - 1, 80);
                    app.write_if_fresh();
                    Ok(())
                }
                Ok(_) => app.open_path(path, 80).map(|_| ()),
                Err(why) => Err(why),
            };
            if let Err(why) = opened {
                app.status_message = Some(why);
            }
        }
        Ok(app)
    }

    pub fn active_view(&self) -> &View {
        &self.views[self.active]
    }

    pub fn active_view_mut(&mut self) -> &mut View {
        &mut self.views[self.active]
    }

    pub fn active_buffer(&self) -> &Buffer {
        &self.buffers[self.views[self.active].buffer]
    }

    /// The file name of every view's buffer, for the tab bar. Two windows on
    /// the same buffer show the same name.
    pub fn tab_names(&self) -> Vec<String> {
        self.views
            .iter()
            .map(|view| file_name(&self.buffers[view.buffer].path))
            .collect()
    }

    /// Open `path` into the workspace and make it active in the focused
    /// window. If a view is already showing the file, focus that view instead
    /// of duplicating it. A brand-new file never splits the screen on its own;
    /// windows come from explicit `Ctrl-W` splits or from following a link
    /// into a split.
    pub fn open_path(&mut self, path: &Path, width: usize) -> Result<usize, String> {
        self.read_if_there_now(path);
        if let Some(view_index) = self.view_showing(path) {
            self.select_view(view_index);
            return Ok(self.views[view_index].buffer);
        }
        let buffer_index = self.find_or_open_buffer(path)?;
        // A new file nothing was typed into gives its window up, rather
        // than staying behind as an empty tab beside every file opened from
        // it. Only from its one window: a second one is still looking at it.
        let blank = self.views[self.active].buffer;
        let buffer = &self.buffers[blank];
        let untouched = !buffer.named && buffer.text.is_empty();
        let windows = self.views.iter().filter(|view| view.buffer == blank);
        if untouched && windows.count() == 1 {
            self.views[self.active] = self.new_view(buffer_index, width);
            self.focus = Focus::Document;
            self.drag = None;
            self.remove_buffer(blank);
            return Ok(self.views[self.active].buffer);
        }
        self.show_in_new_view(buffer_index, width);
        Ok(buffer_index)
    }

    /// Drop a buffer no view shows any more, and keep the views on theirs.
    fn remove_buffer(&mut self, index: usize) {
        self.buffers.remove(index);
        for view in &mut self.views {
            if view.buffer > index {
                view.buffer -= 1;
            }
        }
    }

    /// Start an empty file in the focused window, in the editor. It is on no
    /// disk until its first save, which asks for its name.
    pub fn new_file(&mut self) {
        // The new file is what the user wants to look at now.
        self.picker = None;
        self.file_search = None;
        self.replace = None;
        self.links_open = false;
        self.stats_open = false;
        self.help_open = false;
        self.focus = Focus::Document;
        let path = free_name(&self.root, &self.buffers);
        self.buffers.push(Buffer::unnamed(path, &self.root));
        let width = self.views[self.active].pane_width();
        self.show_in_new_view(self.buffers.len() - 1, width);
        self.set_mode(Mode::Edit);
    }

    /// A view of a buffer, with the config's defaults.
    fn new_view(&self, buffer_index: usize, width: usize) -> View {
        let buffer = &self.buffers[buffer_index];
        let tab_width = self.config.tab_width;
        let mut view = View::new(buffer_index, &buffer.doc, width, tab_width);
        // A view opened later gets the same wrap default as the first one.
        if !self.config.wrap {
            view.wrap = false;
        }
        view
    }

    /// Give a buffer a view of its own in the focused window.
    fn show_in_new_view(&mut self, buffer_index: usize, width: usize) {
        let view_index = self.views.len();
        let view = self.new_view(buffer_index, width);
        self.views.push(view);
        self.tree.retarget_leaf(self.active, view_index);
        self.active = view_index;
        self.focus = Focus::Document;
    }

    /// Open `path` in a fresh pane split off the focused window, then focus
    /// that pane. Used by "follow in a split"; the "same view" case is
    /// [`App::open_path`].
    fn open_path_split(&mut self, path: &Path, direction: Direction) -> Result<(), String> {
        self.read_if_there_now(path);
        if let Some(view_index) = self.view_showing(path) {
            self.select_view(view_index);
            return Ok(());
        }
        let buffer_index = self.find_or_open_buffer(path)?;
        let width = self.views[self.active].pane_width().max(1);
        let view_index = self.views.len();
        let tab_width = self.config.tab_width;
        let mut view = View::new(
            buffer_index,
            &self.buffers[buffer_index].doc,
            width,
            tab_width,
        );
        // A view opened later gets the same wrap default as the first one.
        if !self.config.wrap {
            view.wrap = false;
        }
        self.views.push(view);
        self.tree.split(self.active, direction, view_index);
        self.active = view_index;
        self.focus = Focus::Document;
        Ok(())
    }

    /// Opening a file that was not there when it was started here, and that
    /// something else has made since: with nothing typed it is read in, and
    /// otherwise the two are different texts and that is said.
    fn read_if_there_now(&mut self, path: &Path) {
        let key = file_key(path);
        let started = |buffer: &Buffer| buffer.fresh && buffer.key == key && key.exists();
        let Some(index) = self.buffers.iter().position(started) else {
            return;
        };
        let buffer = &mut self.buffers[index];
        if buffer.text.is_empty() && buffer.reload().is_ok() {
            buffer.fresh = false;
            buffer.history = History::new();
            self.invalidate_views_for_buffer(index);
        } else {
            let name = file_name(&key);
            self.status_message = Some(format!(
                "this {name} is not the one on disk: F12 saves it by another name"
            ));
        }
    }

    /// The view already showing `path`, if any.
    fn view_showing(&self, path: &Path) -> Option<usize> {
        let key = file_key(path);
        self.views
            .iter()
            .position(|view| self.buffers[view.buffer].key == key)
    }

    /// The buffer for `path`, reading it in if it is not open yet.
    fn find_or_open_buffer(&mut self, path: &Path) -> Result<usize, String> {
        let key = file_key(path);
        if let Some(buffer_index) = self.buffers.iter().position(|buffer| buffer.key == key) {
            return Ok(buffer_index);
        }
        let buffer = Buffer::open_in(path, &self.root)?;
        self.buffers.push(buffer);
        self.freshen_all();
        Ok(self.buffers.len() - 1)
    }

    /// Close the active view (and its window, if it has one). Returns `true`
    /// when that was the last view and nothing is unsaved, so the caller
    /// should quit.
    ///
    /// Closing the last window is quitting, and goes through the quit
    /// prompt when anything is unsaved. Closing the only window on a buffer
    /// with unsaved edits is refused with a message that says how to keep
    /// or drop them, since a window close is not where anyone expects to
    /// lose work. Until milestone 17 both dropped the edits without a word.
    pub fn close_active(&mut self) -> bool {
        if self.views.is_empty() {
            return true;
        }
        if self.views.len() == 1 {
            return self.request_quit(false);
        }
        let removed = self.active;
        let removed_buffer = self.views[removed].buffer;
        let only_window = self
            .views
            .iter()
            .filter(|view| view.buffer == removed_buffer)
            .count()
            == 1;
        if only_window && self.buffers[removed_buffer].modified {
            self.status_message = Some(format!(
                "{} has unsaved changes: Ctrl-S saves them, Ctrl-Q quits",
                file_name(&self.buffers[removed_buffer].path)
            ));
            return false;
        }
        // A drag in progress was over this window, or over one whose index
        // is about to change; either way it has nothing left to hold.
        // Found by the milestone 17 mouse fuzz.
        self.drag = None;
        let tree_empty = self.tree.remove_leaf(removed);
        self.views.remove(removed);
        self.tree.shift_down(removed);
        if !self.views.iter().any(|view| view.buffer == removed_buffer) {
            self.remove_buffer(removed_buffer);
        }
        if self.views.is_empty() {
            return true;
        }
        self.active = self.active.min(self.views.len() - 1);
        // Re-attach the focused view to a window.
        let mut leaves = Vec::new();
        self.tree.leaves(&mut leaves);
        if leaves.is_empty() {
            self.tree = Window::new(self.active);
        } else if !leaves.contains(&self.active) {
            self.tree.retarget_leaf(leaves[0], self.active);
        }
        let _ = tree_empty;
        false
    }

    /// Focus `index`, raising it into the focused window if it was hidden.
    fn select_view(&mut self, index: usize) {
        if index >= self.views.len() {
            return;
        }
        let previous = self.active;
        self.active = index;
        self.focus = Focus::Document;
        if !self.tree.contains(index) {
            self.tree.retarget_leaf(previous, index);
        }
    }

    pub fn next_view(&mut self) {
        if !self.views.is_empty() {
            self.select_view((self.active + 1) % self.views.len());
        }
    }

    pub fn previous_view(&mut self) {
        if !self.views.is_empty() {
            self.select_view((self.active + self.views.len() - 1) % self.views.len());
        }
    }

    /// Open a second window onto the active buffer (a split). The focused
    /// window keeps the active view; the new view gets the same buffer and
    /// viewport properties but a clean scroll.
    /// Open another view on the focused window's buffer. `SameView` is not a
    /// split and falls back to stacking rather than splitting sideways by
    /// accident.
    pub fn split(&mut self, mode: SplitMode) {
        let direction = match mode {
            SplitMode::SameView => Direction::Stacked,
            SplitMode::Split(direction) => direction,
        };
        let active = self.active;
        let buffer_index = self.views[active].buffer;
        let width = self.views[active].pane_width();
        let view_index = self.views.len();
        let tab_width = self.config.tab_width;
        let mut view = View::new(
            buffer_index,
            &self.buffers[buffer_index].doc,
            width,
            tab_width,
        );
        // A view opened later gets the same wrap default as the first one.
        if !self.config.wrap {
            view.wrap = false;
        }
        self.views.push(view);
        self.tree.split(active, direction, view_index);
    }

    /// Move the focus `by` places along: the panel on the left, the windows in
    /// the order they are read in and the panel on the right, the ends joined.
    pub fn step_window(&mut self, by: isize) {
        let mut leaves = Vec::new();
        self.tree.leaves(&mut leaves);
        let [left, right] = self.open_panels();
        let panel = |panel: Panel| (Focus::Panel(panel), 0);
        let mut stops: Vec<(Focus, usize)> = left.map(panel).into_iter().collect();
        stops.extend(leaves.into_iter().map(|view| (Focus::Document, view)));
        stops.extend(right.map(panel));
        let here = match self.focus {
            Focus::Document => (Focus::Document, self.active),
            focus => (focus, 0),
        };
        let at = stops.iter().position(|stop| *stop == here).unwrap_or(0);
        let to = (at as isize + by).rem_euclid(stops.len() as isize);
        match stops[to as usize] {
            (Focus::Document, view) => {
                self.focus = Focus::Document;
                self.active = view;
            }
            (Focus::Panel(panel), _) => self.focus_panel(panel),
        }
    }

    /// Close every window except the focused one, and every tab but its own
    /// and those with changes not saved, which would be lost.
    pub fn keep_only(&mut self) {
        if self.views.len() <= 1 {
            return;
        }
        let kept = self.views.remove(self.active);
        let mut unsaved = Vec::new();
        let mut held = vec![kept.buffer];
        for view in std::mem::take(&mut self.views) {
            if self.buffers[view.buffer].modified && !held.contains(&view.buffer) {
                held.push(view.buffer);
                unsaved.push(view);
            }
        }
        if let Some(view) = unsaved.first() {
            let name = file_name(&self.buffers[view.buffer].path);
            self.status_message = Some(match unsaved.len() {
                1 => format!("{name} stays open: it has changes not saved"),
                n => format!("{n} files stay open: they have changes not saved"),
            });
        }
        self.views.push(kept);
        self.views.extend(unsaved);
        self.drag = None;
        self.tree = Window::new(0);
        self.active = 0;
        self.gc_buffers();
    }

    /// Drop buffers no view references, keeping the rest in first-use order and
    /// remapping every view's buffer index.
    fn gc_buffers(&mut self) {
        let mut seen: Vec<usize> = Vec::new();
        for view in &self.views {
            if !seen.contains(&view.buffer) {
                seen.push(view.buffer);
            }
        }
        let mut pool: Vec<Option<Buffer>> = std::mem::take(&mut self.buffers)
            .into_iter()
            .map(Some)
            .collect();
        let mut map = vec![0usize; pool.len()];
        let mut rebuilt = Vec::with_capacity(seen.len());
        for (new_index, &old_index) in seen.iter().enumerate() {
            map[old_index] = new_index;
            rebuilt.push(pool[old_index].take().expect("each buffer referenced once"));
        }
        for view in &mut self.views {
            view.buffer = map[view.buffer];
        }
        self.buffers = rebuilt;
    }

    /// Move the focused window's edge one step towards `side`.
    pub fn resize_window(&mut self, side: Side) {
        self.tree.move_edge(self.active, side);
    }

    pub fn equalize(&mut self) {
        self.tree.equalize();
    }

    /// Rebuild a view's layout for a new content width, if it changed.
    fn relayout_view(&mut self, index: usize, width: usize) {
        let width = width.max(1);
        self.views[index].pane_width = width;
        if self.views[index].mode.is_edit() {
            self.sync_live(index);
            return;
        }
        let buffer_index = self.views[index].buffer;
        // A layout at the right width is still stale if pictures can be
        // drawn now and it was built before the cell size was known.
        let wants_images = self.kitty
            && self.cell_px.0 > 0
            && !self.views[index].images_planned
            && !self.buffers[buffer_index].doc.images.is_empty();
        if self.views[index].layout_width == width && !wants_images {
            return;
        }
        let plan = self.image_plan_for(buffer_index);
        self.views[index].relayout(&self.buffers[buffer_index].doc, width, plan.as_ref());
    }

    /// Bring what the editor shows of a view up to date with its text, its
    /// width and its cursor's line.
    ///
    /// Everything that turns a place in the text into a cell, or the other
    /// way, calls this first. It costs a comparison when nothing changed.
    fn sync_live(&mut self, index: usize) {
        let view = &mut self.views[index];
        let buffer_index = view.buffer;
        let text = &self.buffers[buffer_index].text;
        let line = view.cursor.line;
        let (width, wrap, tab_width) = (view.pane_width.max(1), view.wrap, view.tab_width);
        if let Some(live) = &mut view.live
            && live.fits(width, wrap, tab_width)
        {
            if live.text() == text {
                live.activate(line);
                return;
            }
            // Rendering takes a millisecond a thousand lines, on every key.
            if edit::line_count(text) > LONG_FILE && live.retype(text, line) {
                return;
            }
        }
        self.freshen(buffer_index);
        let plan = self.image_plan_for(buffer_index);
        let buffer = &self.buffers[buffer_index];
        self.views[index].live = Some(Live::build(
            &buffer.doc,
            &buffer.text,
            width,
            wrap,
            tab_width,
            line,
            plan.as_ref(),
        ));
    }

    /// The focused view as the editor shows it, up to date.
    fn live(&mut self) -> &Live {
        self.sync_live(self.active);
        let live = &self.active_view().live;
        live.as_ref().expect("sync_live leaves one")
    }

    /// The image plan for a buffer's layout: every picture the document
    /// names, decoded (once) for its size. `None` when the terminal cannot
    /// draw, has not said how big a cell is, or the document has no images.
    fn image_plan_for(&mut self, buffer_index: usize) -> Option<ImagePlan> {
        if !self.kitty || self.cell_px.0 == 0 || self.cell_px.1 == 0 {
            return None;
        }
        let buffer = &self.buffers[buffer_index];
        if buffer.doc.images.is_empty() {
            return None;
        }
        let path = buffer.path.clone();
        let targets: Vec<String> = buffer
            .doc
            .images
            .iter()
            .map(|image| image.target.clone())
            .collect();
        let mut sizes = std::collections::HashMap::new();
        for target in targets {
            if let Some(file) = images::locate(&path, &target)
                && let Some(size) = self.images.size_of(&file)
            {
                sizes.insert(target, size);
            }
        }
        Some(ImagePlan {
            cell: self.cell_px,
            max_rows: self.image_rows_cap.max(1),
            sizes,
        })
    }

    /// Take the terminal's word for its cell size and the body height, and
    /// drop every layout if either changed: the rows a picture needs depend
    /// on both.
    pub fn update_cells(&mut self, cell: (u32, u32), body_height: usize) {
        let cap = (body_height / 2).max(1);
        if (cell, cap) == (self.cell_px, self.image_rows_cap) {
            return;
        }
        self.cell_px = cell;
        self.image_rows_cap = cap;
        for view in &mut self.views {
            view.invalidate_layout();
            view.live = None;
        }
    }

    /// Every picture on screen this frame: each view's reservations that the
    /// scroll leaves in view, cropped to what shows, and none under an
    /// overlay.
    pub fn image_placements(&self, leaves: &[(usize, Rect)]) -> Vec<Placed> {
        let mut out = Vec::new();
        for &(view_index, area) in leaves {
            let area = ui::pane_inner(area);
            let view = &self.views[view_index];
            let pictures: Vec<Placement> = match &view.live {
                Some(live) if view.mode.is_edit() => live.pictures().collect(),
                _ if view.mode.is_edit() => Vec::new(),
                _ => view.layout.images.clone(),
            };
            let is_active = view_index == self.active;
            // The help window is centered on the screen and spans the
            // windows, so no picture may draw while it is up; the other
            // overlays sit in the focused window only.
            if self.help_open
                || self.save_as.is_some()
                || self.menu.is_some()
                || self.file_menu().is_some()
                || (is_active && self.overlay_covers())
            {
                continue;
            }
            let visible = area.height as usize;
            if visible == 0 {
                continue;
            }
            let buffer = &self.buffers[view.buffer];
            for placement in &pictures {
                let Some(file) = images::locate(&buffer.path, &placement.target) else {
                    continue;
                };
                let Some(loaded) = self.images.loaded(&file) else {
                    continue;
                };
                let first = placement.row;
                let last = first + placement.rows;
                let top = view.scroll;
                let bottom = view.scroll + visible;
                if last <= top || first >= bottom {
                    continue;
                }
                let hidden_top = top.saturating_sub(first);
                let hidden_bottom = last.saturating_sub(bottom);
                let shown = placement.rows - hidden_top - hidden_bottom;
                if shown == 0 {
                    continue;
                }
                // The crop is the same fraction of the picture as the rows
                // hidden are of the rows reserved.
                let row_px = |rows: usize| (loaded.height as usize * rows / placement.rows) as u32;
                let y = row_px(hidden_top);
                let h = row_px(hidden_top + shown) - y;
                out.push(Placed {
                    id: loaded.id,
                    col: area.x,
                    row: area.y + (first.max(top) - top) as u16,
                    cols: placement.cols.min(area.width as usize) as u16,
                    rows: shown as u16,
                    crop: (0, y, loaded.width, h.max(1)),
                });
            }
        }
        out
    }

    /// Something painted over the active window that a picture must not
    /// cover. The outline is a panel beside the windows, not over them, and
    /// a prompt takes one row, which `image_placements` leaves clear.
    fn overlay_covers(&self) -> bool {
        self.picker.is_some()
            || self.file_search.is_some()
            || self.replace.is_some()
            || self.links_open
            || self.stats_open
            || self.help_open
    }

    /// The bytes that bring the terminal's pictures in line with this
    /// frame: pixels it has not been sent, pixels it should let go of, and
    /// the placements, if they moved.
    pub fn image_bytes(&mut self, leaves: &[(usize, Rect)]) -> Vec<u8> {
        let wanted = self.image_placements(leaves);
        let mut out = Vec::new();
        for id in std::mem::take(&mut self.images.retired) {
            if self.transmitted.remove(&id) {
                kitty::delete_image(&mut out, id);
            }
        }
        for placed in &wanted {
            if self.transmitted.contains(&placed.id) {
                continue;
            }
            if let Some(loaded) = self.images.by_id(placed.id) {
                let (format, bytes) = match &loaded.data {
                    images::Pixels::Rgba(bytes) => (kitty::Format::Rgba, bytes),
                    images::Pixels::Png(bytes) => (kitty::Format::Png, bytes),
                };
                kitty::transmit(
                    &mut out,
                    loaded.id,
                    format,
                    loaded.width,
                    loaded.height,
                    bytes,
                );
                self.transmitted.insert(placed.id);
            }
        }
        if kitty::frame(&mut out, &wanted, &self.placed) {
            self.placed = wanted;
        }
        out
    }

    fn invalidate_layout(&mut self) {
        self.active_view_mut().invalidate_layout();
    }

    /// The largest representable scroll offset for a viewport of `height` rows.
    fn max_scroll(&self, view_height: usize) -> usize {
        self.active_view()
            .row_count()
            .saturating_sub(view_height.max(1))
    }

    /// Clamp one window's scroll so its viewport covers real rows.
    /// Scroll one window, which is not necessarily the focused one: the mouse
    /// wheel moves what the pointer is over.
    fn scroll_view_by(&mut self, index: usize, down: bool, amount: usize, view_height: usize) {
        if index >= self.views.len() {
            return;
        }
        let scroll = self.views[index].scroll;
        self.views[index].scroll = if down {
            scroll.saturating_add(amount)
        } else {
            scroll.saturating_sub(amount)
        };
        self.clamp_view_scroll(index, view_height);
    }

    /// What a left click in a window's content means: follow a link, tick a
    /// checkbox, or nothing.
    ///
    /// Returns whether the click did something beyond moving the focus, so
    /// the caller can leave a plain click as a plain focus change.
    ///
    /// Only these two, and deliberately: they are the things a reader can
    /// point at that have an action attached. A click on a heading or a word
    /// of prose has nothing to do, and inventing something for it - jumping,
    /// selecting, placing a cursor the reader does not have - would be a
    /// surprise rather than a feature.
    fn click_in_document(&mut self, view_index: usize, area: Rect, column: u16, row: u16) -> bool {
        let Some(view) = self.views.get(view_index) else {
            return false;
        };
        let Some(offset) = row.checked_sub(area.y) else {
            return false;
        };
        let display_row = view.scroll + offset as usize;
        let Some(line) = view.layout.rows.get(display_row) else {
            return false;
        };
        let line_source = line.source_line;
        // A fixed row is panned, so the column clicked is further along the
        // row than it is on the screen.
        let within =
            (column.saturating_sub(area.x)) as usize + if line.fixed { view.x_scroll } else { 0 };
        let Some(span) = line.span_at(within) else {
            return false;
        };
        match span.role {
            Role::Link => {
                // The span's text is the link's text, which is what pairs it
                // with an entry: the model records a link by text and source
                // line, not by the columns it was painted at.
                let target = self
                    .active_links()
                    .iter()
                    .find(|link| link.source_line == line_source && link.text == span.text)
                    .map(|link| link.target.clone());
                match target {
                    Some(target) => {
                        self.follow_target(&target, SplitMode::SameView);
                        true
                    }
                    None => false,
                }
            }
            Role::TaskList => self.toggle_task_on_line(line_source),
            _ => false,
        }
    }

    /// Put the cursor where the editor was clicked, and select by the
    /// click: one press places the cursor and drops any selection, a second
    /// on the same cell takes the word under it, a third the line, and a
    /// press with `Shift` held extends the selection to the click as
    /// `Shift` with an arrow does. A press below the last line is a press
    /// at the end of the text. Returns where the press landed, which is
    /// where a drag that follows it grows from.
    ///
    /// What is under the pointer is the text's own only on the cursor's line;
    /// elsewhere it is what that renders to, and [`Live::place_at`] says which
    /// character it came from. Clicking either half of a wide character or
    /// anywhere inside a tab lands on that character. The first press shows
    /// the line's marks and so moves its text: the presses after it are at
    /// the place it found, not at whatever has moved under the pointer.
    ///
    /// The window clicked is already focused by the time this runs.
    fn click_in_editor(
        &mut self,
        view_index: usize,
        area: Rect,
        column: u16,
        offset: u16,
        shift: bool,
        clicks: u8,
    ) -> Cursor {
        self.views[view_index].pane_width = area.width.max(1) as usize;
        self.sync_live(view_index);
        let view = &self.views[view_index];
        let text = &self.buffers[view.buffer].text;
        let within = (column.saturating_sub(area.x)) as usize + view.x_scroll;
        let live = view.live.as_ref().expect("sync_live leaves one");
        // Below the last row is the end of the text, which is where every
        // editor puts a click there. It did nothing until milestone 14.
        let row = view.scroll + offset as usize;
        let target = if clicks > 1 && !shift {
            view.cursor
        } else {
            live.place_at(row, within)
        };
        // A line that wraps differently as typed must not slide away from
        // under the pointer.
        let settle = clicks <= 1 && row < live.row_count();
        let line = target.line;
        let (anchor, cursor) = if shift {
            (view.anchor.or(Some(view.cursor)), target)
        } else {
            match clicks {
                2 => {
                    let (from, to) = edit::word_bounds(text, target);
                    (Some(from), to)
                }
                // The line with its newline, so cutting a triple-click
                // takes the line out whole rather than leaving a blank one.
                3 => {
                    let (from, to) = edit::line_span(text, line);
                    (Some(from), to)
                }
                _ => (None, target),
            }
        };
        let view = &mut self.views[view_index];
        view.anchor = anchor;
        view.cursor = cursor;
        // A click says where the cursor goes, which is also where vertical
        // motion should aim from now.
        view.goal_col = None;
        if settle {
            self.sync_live(view_index);
            let view = &mut self.views[view_index];
            let live = view.live.as_ref().expect("sync_live leaves one");
            view.scroll = live.cell_of(target).0.saturating_sub(offset as usize);
        }
        // The drag that may follow grows from where the press landed, not
        // from the cursor a double-click left at the word's end.
        target
    }

    /// Count a press: how many in a row have landed on this cell within the
    /// double-click interval, wrapping after three so a fourth starts over.
    /// The time is an argument so a test can hand one in.
    pub fn register_click(&mut self, column: u16, row: u16, now: Instant) -> u8 {
        let count = match self.last_click {
            Some(last)
                if last.column == column
                    && last.row == row
                    && now.duration_since(last.at) <= DOUBLE_CLICK =>
            {
                last.count % 3 + 1
            }
            _ => 1,
        };
        self.last_click = Some(Click {
            at: now,
            column,
            row,
            count,
        });
        count
    }

    /// Move the cursor to the pointer during a text drag, growing the
    /// selection from the cursor the press left. A pointer above the pane
    /// means the row above the scroll and one below it the row below the
    /// last, so the pane follows a drag past its edge; the event loop
    /// applies the last position again on a tick while the pointer stands
    /// still there, since a terminal reports a drag only while it moves.
    ///
    /// By character, the anchor is set the first time the pointer leaves
    /// the press cell and dropped if it comes back, so a press that never
    /// moved selects nothing and the status line does not say `SELECT`
    /// over an empty span. An anchor that was already somewhere else - a
    /// `Shift` press put it there - is kept and extended from. By word or
    /// by line, after a double- or triple-click, the selection runs from
    /// the origin's word or line to the pointer's, whole, turning around
    /// when the pointer is before the origin; the pointer back inside the
    /// origin's word or line leaves that word or line selected.
    fn drag_text(
        &mut self,
        view_index: usize,
        origin: Cursor,
        unit: Unit,
        area: Rect,
        column: u16,
        row: u16,
    ) {
        // `area` is the content rectangle, inside the box.
        let height = (area.height as usize).max(1);
        let width = (area.width as usize).max(1);
        self.views[view_index].pane_width = width;
        self.sync_live(view_index);
        let view = &self.views[view_index];
        let text = &self.buffers[view.buffer].text;
        let live = view.live.as_ref().expect("sync_live leaves one");
        let at = if row < area.y {
            view.scroll.saturating_sub(1)
        } else if (row - area.y) as usize >= height {
            view.scroll + height
        } else {
            view.scroll + (row - area.y) as usize
        }
        .min(live.row_count() - 1);
        let within = if column < area.x {
            view.x_scroll.saturating_sub(1)
        } else {
            (column - area.x) as usize + view.x_scroll
        };
        // The press moved the text of its line by showing its marks, so back
        // on the cell it was on is back where it landed.
        let pressed = self
            .last_click
            .is_some_and(|click| (click.column, click.row) == (column, row));
        let pointer = if pressed && live.locate(at).is_some_and(|(line, _)| line == origin.line) {
            origin
        } else {
            live.place_at(at, within)
        };
        let before = (pointer.line, pointer.col) < (origin.line, origin.col);
        let (anchor, cursor) = match unit {
            Unit::Char => {
                let anchor = if view.anchor.is_none_or(|anchor| anchor == origin) {
                    (pointer != origin).then_some(origin)
                } else {
                    view.anchor
                };
                (anchor, pointer)
            }
            Unit::Word => {
                let (from, to) = edit::word_bounds(text, origin);
                let (at_from, at_to) = edit::word_bounds(text, pointer);
                if before {
                    (Some(to), at_from)
                } else {
                    (Some(from), at_to)
                }
            }
            Unit::Line => {
                let (from, to) = edit::line_span(text, origin.line);
                let (at_from, at_to) = edit::line_span(text, pointer.line);
                if pointer.line < origin.line {
                    (Some(to), at_from)
                } else {
                    (Some(from), at_to)
                }
            }
        };
        let view = &mut self.views[view_index];
        view.anchor = anchor;
        view.cursor = cursor;
        view.goal_col = None;
        self.ensure_cursor_visible(height, width);
    }

    /// Whether anything is covering the document: an overlay, a panel, a
    /// prompt or a confirmation.
    ///
    /// Mirrors the chain in `dispatch`, which decides the same thing for
    /// keys. The in-file search bar is not among them: it is one row and the
    /// document is still there to be read and scrolled.
    fn overlay_open(&self) -> bool {
        self.picker.is_some()
            || self.file_search.is_some()
            || self.replace.is_some()
            || self.links_open
            || self.stats_open
            || self.help_open
            || self.command.is_some()
            || self.confirm_quit
            || self.confirm_replace
            || self.confirm_create.is_some()
            || self.save_as.is_some()
            || self.delete_question().is_some()
    }

    fn clamp_view_scroll(&mut self, index: usize, view_height: usize) {
        let max = self.views[index]
            .row_count()
            .saturating_sub(view_height.max(1));
        self.views[index].scroll = self.views[index].scroll.min(max);
    }

    pub fn clamp_scroll(&mut self, view_height: usize) {
        self.clamp_view_scroll(self.active, view_height);
    }

    pub fn scroll_up(&mut self) {
        self.active_view_mut().scroll = self.active_view().scroll.saturating_sub(1);
    }

    pub fn scroll_down(&mut self) {
        self.active_view_mut().scroll = self.active_view().scroll.saturating_add(1);
    }

    pub fn scroll_up_by(&mut self, amount: usize) {
        self.active_view_mut().scroll = self.active_view().scroll.saturating_sub(amount);
    }

    pub fn scroll_down_by(&mut self, amount: usize) {
        self.active_view_mut().scroll = self.active_view().scroll.saturating_add(amount);
    }

    // -- outline ------------------------------------------------------------

    fn jump_to_heading(&mut self, index: usize) {
        let buffer_index = self.views[self.active].buffer;
        let Some(row_index) = self.buffers[buffer_index]
            .doc
            .headings
            .get(index)
            .map(|heading| heading.row_index)
        else {
            return;
        };
        self.outline_selection = index;
        if self.is_editing() {
            let line = self.buffers[buffer_index].doc.headings[index].source_line;
            self.clear_selection();
            self.set_cursor(Cursor::new(line.saturating_sub(1), 0));
            return;
        }
        if let Some(display) = self.views[self.active]
            .layout
            .display_row_for_logical(row_index)
        {
            self.views[self.active].scroll = display;
        }
    }

    /// Reveal the next image's path, and bring that image into view.
    ///
    /// A terminal cannot show the picture, so an image renders as
    /// `[image: alt]` - which leaves the reader unable to tell what the
    /// placeholder stands for. `M` walks the document's images in order,
    /// names the target in the status line and puts the placeholder at the
    /// top of the pane, so the path and the thing it belongs to are on
    /// screen together. Inline preview stays deferred.
    pub fn reveal_image(&mut self) -> bool {
        let buffer_index = self.active_view().buffer;
        let total = self.buffers[buffer_index].doc.images.len();
        if total == 0 {
            self.status_message = Some("no images in this file".to_string());
            return false;
        }
        let index = self.image_reveal % total;
        let image = self.buffers[buffer_index].doc.images[index].clone();
        self.image_reveal = (index + 1) % total;
        if let Some(display) = self.active_view().layout.display_row_for_logical(image.row) {
            self.active_view_mut().scroll = display;
        }
        let alt = if image.alt.is_empty() {
            "image"
        } else {
            image.alt.as_str()
        };
        // When the terminal could have drawn it and did not, say why.
        let reason = if self.kitty {
            let path = self.buffers[buffer_index].path.clone();
            images::locate(&path, &image.target)
                .and_then(|file| self.images.failure(&file).map(|why| format!("; {why}")))
                .unwrap_or_default()
        } else {
            String::new()
        };
        self.status_message = Some(format!(
            "{alt} -> {} ({}/{total}){reason}",
            image.target,
            index + 1
        ));
        true
    }

    /// Jump between a footnote reference and its definition.
    ///
    /// The first footnote at or below the top of the pane decides, for the
    /// same reason `Space` acts on the first checkbox in view: the rendered
    /// view has no cursor to anchor a choice on. A reference goes to its
    /// definition and a definition goes back to its first reference, and
    /// because the jump puts its target at the top of the pane, pressing the
    /// key again reverses it.
    pub fn jump_footnote(&mut self) -> bool {
        let view = self.active_view();
        let Some(from) = view.layout.rows.get(view.scroll).map(|row| row.logical) else {
            self.status_message = Some("no footnotes in this file".to_string());
            return false;
        };
        let target = self.buffers[view.buffer].doc.footnote_jump(from);
        let display = target.and_then(|row| self.active_view().layout.display_row_for_logical(row));
        match display {
            Some(display) => {
                self.active_view_mut().scroll = display;
                true
            }
            None => {
                self.status_message = Some("no footnote below here".to_string());
                false
            }
        }
    }

    /// Jump to the previous (`dir < 0`) or next (`dir > 0`) heading relative
    /// to the current scroll position.
    pub fn step_heading(&mut self, dir: i32) {
        let buffer_index = self.views[self.active].buffer;
        if self.buffers[buffer_index].doc.headings.is_empty() {
            return;
        }
        let current = self.views[self.active].scroll;
        let layout = &self.views[self.active].layout;
        let candidates: Vec<usize> = self.buffers[buffer_index]
            .doc
            .headings
            .iter()
            .enumerate()
            .filter_map(|(index, heading)| {
                let display = layout.display_row_for_logical(heading.row_index)?;
                if (dir > 0 && display > current) || (dir < 0 && display < current) {
                    Some(index)
                } else {
                    None
                }
            })
            .collect();
        let target = if dir > 0 {
            candidates.first().copied()
        } else {
            candidates.last().copied()
        };
        if let Some(index) = target {
            self.jump_to_heading(index);
        }
    }

    // -- search -------------------------------------------------------------

    pub fn open_search(&mut self) {
        self.focus = Focus::Document;
        let view = self.active_view_mut();
        view.search.open = true;
        view.search.query.clear();
        view.search.pattern = None;
        view.search.matches.clear();
        view.search.cursor = 0;
    }

    fn refresh_search(&mut self) {
        let buffer_index = self.views[self.active].buffer;
        self.freshen(buffer_index);
        let pattern = Pattern::new(&self.views[self.active].search.query);
        let matches = pattern
            .as_ref()
            .map(|pattern| pattern.find_in_lines(&self.buffers[buffer_index].doc.source_lines))
            .unwrap_or_default();
        let view = self.active_view_mut();
        view.search.pattern = pattern;
        view.search.matches = matches;
        view.search.cursor = 0;
    }

    fn jump_to_search_match(&mut self, index: usize) {
        let buffer_index = self.views[self.active].buffer;
        let Some(line) = self.views[self.active]
            .search
            .matches
            .get(index)
            .map(|match_| match_.line)
        else {
            return;
        };
        if self.views[self.active].mode.is_edit() {
            // Byte offsets into the source line, and the cursor wants a
            // character column.
            let byte_start = self.views[self.active].search.matches[index].byte_start;
            let text = &self.buffers[buffer_index].text;
            let col = edit::line_at(text, line - 1)
                .char_indices()
                .take_while(|(byte, _)| *byte < byte_start)
                .count();
            let view = self.active_view_mut();
            view.anchor = None;
            view.cursor = Cursor::new(line - 1, col);
            view.goal_col = None;
            return;
        }
        if let Some(logical) = self.buffers[buffer_index]
            .doc
            .rows
            .iter()
            .position(|row| row.source_line == line)
            && let Some(display) = self.views[self.active]
                .layout
                .display_row_for_logical(logical)
        {
            self.views[self.active].scroll = display;
        }
    }

    fn next_search_match(&mut self) {
        if self.views[self.active].search.matches.is_empty() {
            return;
        }
        let len = self.views[self.active].search.matches.len();
        self.active_view_mut().search.cursor = (self.views[self.active].search.cursor + 1) % len;
        let cursor = self.views[self.active].search.cursor;
        self.jump_to_search_match(cursor);
    }

    // -- overlays -----------------------------------------------------------

    pub fn open_stats(&mut self) {
        let buffer_index = self.views[self.active].buffer;
        self.stats = stats::compute(&self.buffers[buffer_index].text);
        self.stats_open = true;
    }

    pub fn open_help(&mut self) {
        self.help_open = true;
        self.help_scroll = 0;
        self.help_page = 0;
    }

    // -- fuzzy picker -------------------------------------------------------

    pub fn open_picker(&mut self) {
        let all = files::scan_markdown(&self.root);
        self.picker = Some(PickerState {
            query: String::new(),
            results: all.clone(),
            all,
            selection: 0,
        });
    }

    fn refresh_picker(&mut self) {
        let root = self.root.clone();
        let Some(picker) = &mut self.picker else {
            return;
        };
        // The query is matched against what the picker shows, the path under
        // the root, and not the root itself: every file shares the root, so
        // a letter in it would let every file match whatever was typed.
        let candidates: Vec<String> = picker
            .all
            .iter()
            .map(|path| {
                path.strip_prefix(&root)
                    .unwrap_or(path)
                    .display()
                    .to_string()
            })
            .collect();
        let ranked = files::fuzzy_match(&picker.query, &candidates);
        picker.results = ranked
            .into_iter()
            .map(|index| picker.all[index].clone())
            .collect();
        picker.selection = 0;
    }

    fn picker_move(&mut self, delta: i32) {
        if let Some(picker) = &mut self.picker
            && !picker.results.is_empty()
        {
            let len = picker.results.len() as i32;
            picker.selection = (picker.selection as i32 + delta).rem_euclid(len) as usize;
        }
    }

    fn picker_activate(&mut self) {
        let Some(picker) = &self.picker else {
            return;
        };
        let Some(path) = picker.results.get(picker.selection).cloned() else {
            return;
        };
        let width = self.views[self.active].pane_width();
        self.picker = None;
        let _ = self.open_path(&path, width);
    }

    // -- cross-file search --------------------------------------------------

    /// The most hits the overlay will show, to keep a common word from
    /// ballooning the list (and the scan bounded).
    const MAX_FILE_HITS: usize = 500;

    pub fn open_file_search(&mut self) {
        self.file_search = Some(FileSearchState {
            query: String::new(),
            hits: Vec::new(),
            selection: 0,
        });
    }

    fn refresh_file_search(&mut self) {
        let root = self.root.clone();
        let Some(state) = &mut self.file_search else {
            return;
        };
        state.hits = files::search_tree(&root, &state.query, Self::MAX_FILE_HITS);
        state.selection = 0;
    }

    fn file_search_move(&mut self, delta: i32) {
        let Some(state) = &mut self.file_search else {
            return;
        };
        let len = state.hits.len();
        if len > 0 {
            state.selection = (state.selection as i32 + delta).rem_euclid(len as i32) as usize;
        }
    }

    /// Open the selected hit's file and scroll to its line.
    fn file_search_activate(&mut self) {
        let Some(state) = &self.file_search else {
            return;
        };
        let Some(hit) = state.hits.get(state.selection).cloned() else {
            return;
        };
        self.file_search = None;
        let width = self.views[self.active].pane_width();
        if self.open_path(&hit.path, width).is_err() {
            return;
        }
        if let Some(display) = self.views[self.active]
            .layout
            .display_row_for_source_line(hit.line)
        {
            self.views[self.active].scroll = display;
        }
    }

    // -- find and replace all -----------------------------------------------

    /// The most occurrences the replace form will list, across all buffers.
    const MAX_REPLACE_HITS: usize = 500;

    pub fn open_replace(&mut self) {
        self.replace = Some(ReplaceState {
            find: String::new(),
            replace: String::new(),
            field: ReplaceField::Find,
            hits: Vec::new(),
            selection: 0,
        });
    }

    /// Recompute the occurrence list from the current find text across every
    /// open buffer.
    fn refresh_replace(&mut self) {
        let find = match &self.replace {
            Some(state) => state.find.clone(),
            None => return,
        };
        let mut hits = Vec::new();
        if !find.is_empty() {
            'outer: for (buffer, data) in self.buffers.iter().enumerate() {
                for occurrence in replace::find_occurrences(&data.text, &find) {
                    let snippet = replace::line_text(&data.text, occurrence.line)
                        .trim()
                        .to_string();
                    hits.push(ReplaceHit {
                        buffer,
                        occurrence,
                        snippet,
                        checked: true,
                    });
                    if hits.len() >= Self::MAX_REPLACE_HITS {
                        break 'outer;
                    }
                }
            }
        }
        if let Some(state) = &mut self.replace {
            state.hits = hits;
            state.selection = 0;
        }
    }

    fn replace_move(&mut self, delta: i32) {
        let Some(state) = &mut self.replace else {
            return;
        };
        let len = state.hits.len();
        if len > 0 {
            state.selection = (state.selection as i32 + delta).rem_euclid(len as i32) as usize;
        }
    }

    fn replace_toggle(&mut self) {
        let Some(state) = &mut self.replace else {
            return;
        };
        if let Some(hit) = state.hits.get_mut(state.selection) {
            hit.checked = !hit.checked;
        }
    }

    /// Tick everything, or untick everything if all are already ticked.
    fn replace_toggle_all(&mut self) {
        let Some(state) = &mut self.replace else {
            return;
        };
        let all_checked = state.hits.iter().all(|hit| hit.checked);
        for hit in &mut state.hits {
            hit.checked = !all_checked;
        }
    }

    fn replace_push_char(&mut self, c: char) {
        match self.replace.as_ref().map(|state| state.field) {
            Some(ReplaceField::Find) => {
                if let Some(state) = &mut self.replace {
                    state.find.push(c);
                }
                self.refresh_replace();
            }
            Some(ReplaceField::Replace) => {
                if let Some(state) = &mut self.replace {
                    state.replace.push(c);
                }
            }
            _ => {}
        }
    }

    fn replace_pop_char(&mut self) {
        match self.replace.as_ref().map(|state| state.field) {
            Some(ReplaceField::Find) => {
                if let Some(state) = &mut self.replace {
                    state.find.pop();
                }
                self.refresh_replace();
            }
            Some(ReplaceField::Replace) => {
                if let Some(state) = &mut self.replace {
                    state.replace.pop();
                }
            }
            _ => {}
        }
    }

    fn replace_set_field(&mut self, field: ReplaceField) {
        if let Some(state) = &mut self.replace {
            state.field = field;
        }
    }

    fn replace_cycle_field(&mut self, forward: bool) {
        let Some(field) = self.replace.as_ref().map(|state| state.field) else {
            return;
        };
        let next = match (field, forward) {
            (ReplaceField::Find, true) => ReplaceField::Replace,
            (ReplaceField::Replace, true) => ReplaceField::List,
            (ReplaceField::List, true) => ReplaceField::Find,
            (ReplaceField::Find, false) => ReplaceField::List,
            (ReplaceField::List, false) => ReplaceField::Replace,
            (ReplaceField::Replace, false) => ReplaceField::Find,
        };
        self.replace_set_field(next);
    }

    /// Ask to apply, but only when something is ticked.
    fn request_replace(&mut self) {
        if self.replace_checked_count() > 0 {
            self.confirm_replace = true;
        }
    }

    /// How many distinct buffers the ticked occurrences live in.
    fn replace_file_count(&self) -> usize {
        self.replace
            .as_ref()
            .map(|state| {
                let mut buffers: Vec<usize> = state
                    .hits
                    .iter()
                    .filter(|hit| hit.checked)
                    .map(|hit| hit.buffer)
                    .collect();
                buffers.sort_unstable();
                buffers.dedup();
                buffers.len()
            })
            .unwrap_or(0)
    }

    /// How many occurrences are ticked.
    fn replace_checked_count(&self) -> usize {
        self.replace
            .as_ref()
            .map(|state| state.hits.iter().filter(|hit| hit.checked).count())
            .unwrap_or(0)
    }

    /// Write the ticked replacements back to their files and reload them.
    fn apply_replace(&mut self) {
        self.confirm_replace = false;
        let Some(state) = self.replace.clone() else {
            return;
        };
        // Gather the ticked occurrences per buffer, in document order.
        let mut per_buffer: Vec<(usize, Vec<Occurrence>, Vec<bool>)> = Vec::new();
        for hit in state.hits.iter().filter(|hit| hit.checked) {
            match per_buffer.last_mut() {
                Some((buffer, occurrences, checked)) if *buffer == hit.buffer => {
                    occurrences.push(hit.occurrence.clone());
                    checked.push(true);
                }
                _ => per_buffer.push((hit.buffer, vec![hit.occurrence.clone()], vec![true])),
            }
        }

        let mut replaced = 0;
        let mut files = 0;
        for (buffer_index, occurrences, checked) in per_buffer {
            let (new_text, count) = replace::apply_selected(
                &self.buffers[buffer_index].text,
                &occurrences,
                &checked,
                &state.replace,
            );
            if count == 0 {
                continue;
            }
            if !self.buffers[buffer_index].named || self.buffers[buffer_index].fresh {
                // A new file is not on disk yet, so the replacing
                // is an edit like any other: undoable, and unsaved.
                let start = Cursor::new(0, 0);
                let buffer = &mut self.buffers[buffer_index];
                let before = std::mem::replace(&mut buffer.text, new_text.clone());
                buffer.history.push(before, start, new_text, start);
                buffer.sync_modified();
                self.buffers[buffer_index].stale = true;
                self.settle_views(buffer_index);
                replaced += count;
                files += 1;
                continue;
            }
            let path = self.buffers[buffer_index].path.clone();
            match std::fs::write(&path, &new_text) {
                Ok(()) => {
                    let _ = self.buffers[buffer_index].reload();
                    self.invalidate_views_for_buffer(buffer_index);
                    replaced += count;
                    files += 1;
                }
                Err(error) => {
                    self.status_message =
                        Some(format!("Could not write {}: {error}", path.display()));
                }
            }
        }
        self.freshen_all();
        self.replace = None;
        if replaced > 0 {
            self.status_message = Some(format!(
                "Replaced {replaced} occurrence(s) in {files} file(s)"
            ));
        }
    }

    /// Drop cached layouts for every view showing `buffer_index`, so they
    /// rebuild from the reloaded document.
    fn invalidate_views_for_buffer(&mut self, buffer_index: usize) {
        for view in self
            .views
            .iter_mut()
            .filter(|view| view.buffer == buffer_index)
        {
            view.invalidate_layout();
            view.scroll = 0;
        }
    }

    /// Bring every buffer's rendered document up to date with its text.
    fn freshen_all(&mut self) {
        for index in 0..self.buffers.len() {
            self.freshen(index);
        }
    }

    // -- editing ----------------------------------------------------------------

    /// Move the focused view into `mode`.
    ///
    /// The window stays where it was: what is at its top while reading is
    /// what is there while editing, and back. From the reader the cursor
    /// starts on that line, so typing continues from where the eye was
    /// instead of jumping to the first line.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode.is_edit() {
            self.focus = Focus::Document;
        }
        let was_reading = self.active_view().mode == Mode::Reading;
        let index = self.active;
        // The source line at the top of the window, from 0.
        let view = self.active_view();
        let top = match &view.live {
            Some(live) if !was_reading => live.locate(view.scroll).map(|(line, _)| line),
            _ => (view.layout.rows.get(view.scroll)).map(|row| row.source_line.saturating_sub(1)),
        }
        .unwrap_or(0);
        if was_reading && mode.is_edit() {
            let view = self.active_view_mut();
            view.mode = mode;
            view.cursor = Cursor::new(top, 0);
            view.goal_col = None;
            view.x_scroll = 0;
            self.clamp_cursor();
            self.active_view_mut().scroll = self.live().first_row(top);
        }
        if !was_reading && mode == Mode::Reading {
            // The reader is about to paint the document, which this buffer's
            // last edits may not be in yet.
            self.freshen(self.active_view().buffer);
            self.active_view_mut().mode = mode;
            self.relayout_view(index, self.active_view().pane_width);
            let view = self.active_view_mut();
            view.x_scroll = 0;
            view.scroll = view
                .layout
                .display_row_for_source_line(top + 1)
                .unwrap_or(view.layout.rows.len().saturating_sub(1));
        }
        self.active_view_mut().mode = mode;
        self.active_view_mut().anchor = None;
        self.clamp_cursor();
    }

    /// Flip between the reader and the editor. The editor side of
    /// the flip lands in insert mode, which is what a user asking to "edit"
    /// this file wants to type into.
    pub fn toggle_mode(&mut self) {
        let mode = self.active_view().mode;
        let next = if mode.is_edit() {
            Mode::Reading
        } else {
            Mode::Edit
        };
        self.set_mode(next);
    }

    // -- the editor's keys ------------------------------------------------------

    /// Put the cursor somewhere, clamped.
    pub fn set_cursor(&mut self, cursor: Cursor) {
        let view = self.active_view_mut();
        view.cursor = cursor;
        view.goal_col = None;
        self.clamp_cursor();
    }

    /// Move the cursor, growing a selection when `select` is held and
    /// dropping one when it is not, which is what `Shift` means to every
    /// editor that has it.
    pub fn move_cursor(&mut self, movement: Movement, select: bool, height: usize) {
        {
            let view = self.active_view_mut();
            if select {
                if view.anchor.is_none() {
                    view.anchor = Some(view.cursor);
                }
            } else {
                view.anchor = None;
            }
        }
        let page = height.max(1) as i32;
        match movement {
            Movement::Left => self.move_cursor_left(),
            Movement::Right => self.move_cursor_right(),
            Movement::Up => self.move_cursor_vertical(-1),
            Movement::Down => self.move_cursor_vertical(1),
            Movement::PageUp => self.move_cursor_vertical(-page),
            Movement::PageDown => self.move_cursor_vertical(page),
            Movement::LineStart => self.move_cursor_line_start(),
            Movement::LineEnd => self.move_cursor_line_end(),
            Movement::WordLeft => {
                let text = self.active_buffer().text.clone();
                let cursor = self.active_view().cursor;
                self.set_cursor(edit::word_prev(&text, cursor));
            }
            Movement::WordRight => {
                let text = self.active_buffer().text.clone();
                let cursor = self.active_view().cursor;
                self.set_cursor(edit::word_start(&text, cursor));
            }
            Movement::DocumentStart => {
                self.set_cursor(edit::document_start());
            }
            Movement::DocumentEnd => {
                let text = self.active_buffer().text.clone();
                self.set_cursor(edit::document_end(&text));
            }
        }
    }

    /// Select the whole buffer: the anchor at the start, the cursor at the
    /// end.
    pub fn select_all(&mut self) {
        let text = self.active_buffer().text.clone();
        let view = self.active_view_mut();
        view.anchor = Some(edit::document_start());
        view.cursor = edit::document_end(&text);
        // The end of the last line, not its start: `document_end` is the
        // last line's first column, and a selection that stopped there
        // would leave that line out.
        view.cursor = edit::move_line_end(&text, view.cursor);
        view.goal_col = None;
    }

    /// Drop the selection, keeping the cursor where it is.
    pub fn clear_selection(&mut self) {
        self.active_view_mut().anchor = None;
    }

    /// The selected span, ordered, or `None` when nothing is selected.
    pub fn selection_range(&self) -> Option<edit::Range> {
        self.selection_range_for(self.active)
    }

    /// The selected span in view `index`, ordered, or `None` when nothing is
    /// selected. The span runs from the anchor to the cursor and stops short
    /// of the character under the cursor, as a selection drawn with
    /// `Shift` and an arrow does everywhere else.
    pub fn selection_range_for(&self, index: usize) -> Option<edit::Range> {
        let view = &self.views[index];
        let anchor = view.anchor?;
        let text = &self.buffers[view.buffer].text;
        let (from, to) = ordered(anchor, view.cursor);
        Some(edit::Range::between(text, from, to, false))
    }

    /// The selection in view `index` as two source cursors, for the painter.
    /// `None` when nothing is selected.
    pub fn selection_cursors_for(&self, index: usize) -> Option<(Cursor, Cursor)> {
        let range = self.selection_range_for(index)?;
        if range.is_empty() {
            return None;
        }
        let view = &self.views[index];
        let text = &self.buffers[view.buffer].text;
        Some((
            Cursor::from_byte(text, range.from),
            Cursor::from_byte(text, range.to.saturating_sub(1)),
        ))
    }

    /// Delete the selection, if there is one with anything in it, leaving
    /// the cursor where it started. Returns whether anything was deleted.
    fn delete_selection(&mut self) -> bool {
        let Some(range) = self.selection_range() else {
            return false;
        };
        self.clear_selection();
        if range.is_empty() {
            return false;
        }
        self.apply_edit(|text, _| edit::delete_range(text, range));
        true
    }

    /// Replace the selection with `s`, or insert `s` at the cursor when
    /// nothing is selected. One undo step either way.
    fn insert_over_selection(&mut self, s: &str) {
        let range = self.selection_range().filter(|range| !range.is_empty());
        self.clear_selection();
        let s = s.to_string();
        self.apply_edit(move |text, cursor| match range {
            Some(range) => {
                let (text, cursor) = edit::delete_range(text, range);
                edit::insert_text(&text, cursor, &s)
            }
            None => edit::insert_text(text, cursor, &s),
        });
    }

    /// Cut the selection, or the cursor's line when nothing is selected.
    pub fn cut_selection(&mut self) {
        if self
            .selection_range()
            .is_some_and(|range| !range.is_empty())
        {
            self.copy_selection();
            self.delete_selection();
            return;
        }
        self.copy_selection();
        self.clear_selection();
        self.delete_line();
    }

    /// Delete the cursor's line, whole.
    pub fn delete_line(&mut self) {
        self.clear_selection();
        self.apply_edit(|text, cursor| edit::delete_lines(text, cursor, 1));
    }

    /// Move to the next (`delta` positive) or previous match of the last
    /// search, in the reader or the editor, with the bar closed: `F3` after
    /// `Ctrl-F` and `Esc`. The matches are recomputed first, because the
    /// text may have changed since the bar was open.
    pub fn find_next(&mut self, delta: i32) {
        let buffer_index = self.views[self.active].buffer;
        let Some(pattern) = self.views[self.active].search.pattern.clone() else {
            self.status_message = Some("nothing to find: Ctrl-F first".to_string());
            return;
        };
        self.freshen(buffer_index);
        let matches = pattern.find_in_lines(&self.buffers[buffer_index].doc.source_lines);
        if matches.is_empty() {
            let query = self.views[self.active].search.query.clone();
            self.status_message = Some(format!("no match for {query}"));
            return;
        }
        let len = matches.len();
        let view = self.active_view_mut();
        let current = view.search.cursor.min(len - 1);
        let next = if view.search.matches.len() == len {
            (current as i64 + delta as i64).rem_euclid(len as i64) as usize
        } else {
            0
        };
        view.search.matches = matches;
        view.search.cursor = next;
        self.jump_to_search_match(next);
        let view = self.active_view();
        self.status_message = Some(format!("{}  ({}/{})", view.search.query, next + 1, len));
    }

    // -- clipboard --------------------------------------------------------------

    /// Copy text to the terminal's clipboard through OSC 52.
    pub fn copy_text(&mut self, text: &str, what: &str) {
        // Emit OSC 52 straight away: the terminal processes the sequence where
        // it lands, so holding it back for the next frame would put the copy
        // after whatever else the frame draws.
        use std::io::Write;
        let sequence = clipboard::osc52(text);
        let mut stdout = std::io::stdout();
        let _ = stdout.write_all(sequence.as_bytes());
        let _ = stdout.flush();
        self.clipboard = Some(text.to_string());
        let lines = text.lines().count().max(1);
        self.status_message = Some(format!("copied {what} ({lines} line(s))"));
    }

    /// Paste from the system clipboard at the cursor.
    ///
    /// Newlines in the pasted text become real newlines in the buffer: it is
    /// inserted through the same path as typing, so it lands as one undoable
    /// step rather than a line at a time.
    pub fn paste(&mut self) -> bool {
        self.paste_from(clipboard::read())
    }

    /// Paste `system`, the system clipboard's text if a helper produced any,
    /// or failing that the text emi's own copies put aside.
    ///
    /// The system clipboard comes first here, the other way round from the
    /// vim keymap's `p`: `Ctrl-V` is the key a CUA user presses after copying
    /// in another program, and a stale copy from inside emi must not shadow
    /// that. Emi's own copy is the fallback, so `Ctrl-C` then `Ctrl-V` still
    /// works on a terminal with no clipboard helper at all, which it used
    /// not to.
    pub fn paste_from(&mut self, system: Option<String>) -> bool {
        let text = match system {
            Some(text) => text,
            None => match self.clipboard.clone() {
                Some(text) if !text.is_empty() => text,
                _ => {
                    self.status_message = Some("no clipboard available".to_string());
                    return false;
                }
            },
        };
        self.insert_over_selection(&text);
        self.status_message = Some("pasted".to_string());
        true
    }

    /// The clipboard contents emi holds from this session's own copies.
    pub fn clipboard_text(&self) -> Option<&str> {
        self.clipboard.as_deref()
    }

    /// Copy the rendered document as plain text.
    pub fn copy_rendered_plain(&mut self) {
        self.freshen(self.active_view().buffer);
        let text = render_out::plain(&self.active_buffer().doc);
        self.copy_text(&text, "rendered, plain");
    }

    /// Copy the rendered document with the reader's colors as ANSI.
    pub fn copy_rendered_ansi(&mut self) {
        self.freshen(self.active_view().buffer);
        let text = ansi_document(&self.active_buffer().doc, &self.theme);
        self.copy_text(&text, "rendered, ANSI");
    }

    /// Write the active document as a standalone HTML file beside itself:
    /// `notes.md` exports to `notes.html`.
    ///
    /// The target is overwritten without asking, which is the convention
    /// every other markdown-to-HTML tool follows and the only one that makes
    /// re-exporting after an edit bearable. The status line names the file
    /// so what was written is never a guess.
    pub fn export_html(&mut self) -> bool {
        // Reachable from the editor by `:`, where the heading the title comes
        // from may not have been rendered since the last keystroke.
        self.freshen(self.active_view().buffer);
        let path = self.export_target("html");
        let html = self.document_html();
        if let Err(err) = std::fs::write(&path, html) {
            self.status_message = Some(format!("cannot write {}: {err}", path.display()));
            return false;
        }
        self.status_message = Some(format!("wrote {}", file_name(&path)));
        true
    }

    /// Write the active document as a PDF, by handing its HTML to whatever
    /// converter the machine has.
    ///
    /// The HTML goes to a temp file, because it is scaffolding when this
    /// works. When it does not, it is the work itself, and emi keeps it
    /// beside the document and says so: an export that leaves nothing behind
    /// because no converter was installed would have thrown away the part it
    /// could do.
    pub fn export_pdf(&mut self) -> bool {
        self.freshen(self.active_view().buffer);
        let pdf_path = absolute(&self.export_target("pdf"));
        let html = self.document_html();
        let (temp_path, temp) = match temp_html(&pdf_path) {
            Ok(made) => made,
            Err(err) => {
                self.status_message = Some(format!("cannot write a temporary file: {err}"));
                return false;
            }
        };
        if let Err(err) = std::io::Write::write_all(&mut { temp }, html.as_bytes()) {
            self.status_message = Some(format!("cannot write {}: {err}", temp_path.display()));
            let _ = std::fs::remove_file(&temp_path);
            return false;
        }

        let configured = self
            .config
            .export
            .as_ref()
            .and_then(|export| export.pdf_command.as_deref());
        let outcome = export::pdf(&temp_path, &pdf_path, configured);
        let kept = match outcome {
            export::Pdf::Made(_) => None,
            // Keep what emi managed to make, under the name the HTML export
            // would have used.
            _ => {
                let beside = self.export_target("html");
                std::fs::copy(&temp_path, &beside).ok().map(|_| beside)
            }
        };
        let _ = std::fs::remove_file(&temp_path);

        let kept_note = match &kept {
            Some(path) => format!("; kept {}", file_name(path)),
            None => String::new(),
        };
        let made = matches!(outcome, export::Pdf::Made(_));
        self.status_message = Some(match outcome {
            export::Pdf::Made(program) => {
                format!("wrote {} with {program}", file_name(&pdf_path))
            }
            export::Pdf::NoConverter => {
                format!("no {} on PATH{kept_note}", export::looked_for())
            }
            export::Pdf::Failed { program, detail } => {
                format!("{program} failed: {detail}{kept_note}")
            }
        });
        made
    }

    /// The active document as a standalone HTML page.
    fn document_html(&self) -> String {
        let buffer = self.active_buffer();
        let css = ui::export_css(self.config.theme);
        export::html(
            &buffer.text,
            &self.document_title(),
            &css,
            Some(buffer.embeds()),
        )
    }

    /// What to call the exported document: its first heading, or the file's
    /// own name when it has none. A browser tab and a PDF's properties both
    /// show this, and "notes" says more there than nothing does.
    fn document_title(&self) -> String {
        let buffer = self.active_buffer();
        match buffer.doc.headings.first() {
            Some(heading) => heading.text.clone(),
            None => buffer
                .path
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_else(|| "emi".to_string()),
        }
    }

    /// The active file's path with its extension replaced.
    fn export_target(&self, extension: &str) -> PathBuf {
        self.active_buffer().path.with_extension(extension)
    }

    /// Copy the buffer's raw source.
    pub fn copy_source(&mut self) {
        let text = self.active_buffer().text.clone();
        self.copy_text(&text, "source");
    }

    /// Copy the selection, or the cursor's line when nothing is selected.
    pub fn copy_selection(&mut self) {
        let Some(range) = self.selection_range() else {
            let index = self.active;
            let buffer_index = self.views[index].buffer;
            let text = self.buffers[buffer_index].text.clone();
            let cursor = self.views[index].cursor;
            let from = Cursor::new(cursor.line, 0);
            let to = Cursor::new(cursor.line + 1, 0);
            let range = edit::Range::between(&text, from, to, false);
            let slice = slice(text.as_str(), range);
            self.copy_text(&slice, "line");
            return;
        };
        let buffer_index = self.active_view().buffer;
        let text = self.buffers[buffer_index].text.clone();
        let slice = slice(text.as_str(), range);
        self.copy_text(&slice, "selection");
    }

    // -- task lists -------------------------------------------------------------

    /// The first task checkbox in the focused view's viewport, as a 1-based
    /// source line.
    ///
    /// The reader has no cursor, so "the checkbox under the cursor" has no
    /// meaning there. The topmost one on screen is the only choice that is
    /// predictable without inventing a cursor for the rendered view, and it
    /// matches how a list is worked through: what you can see is what Space
    /// acts on.
    pub fn visible_task(&self) -> Option<usize> {
        let view = self.active_view();
        let buffer = &self.buffers[view.buffer];
        view.layout
            .rows
            .iter()
            .skip(view.scroll)
            .find(|row| row.spans.iter().any(|span| span.role == Role::TaskList))
            .map(|row| row.source_line)
            .filter(|line| edit::is_task_line(&buffer.text, line.saturating_sub(1)))
    }

    /// Toggle the first task checkbox in view, and write the file.
    ///
    /// Checkboxes auto-write, which is the rider the save model records: a
    /// tick you make while reading is a change you meant to keep, and making
    /// it also save it avoids the half-done state where the render shows a
    /// ticked box that no file has. The toggle is one undo step like any
    /// other edit, so `u` puts the box back - and because the write already
    /// happened, that undo leaves the buffer dirty against the file until the
    /// next save. That is the interaction the roadmap flagged, and it is
    /// visible rather than hidden.
    pub fn toggle_visible_task(&mut self) -> bool {
        let Some(line) = self.visible_task() else {
            self.status_message = Some("no task in view".to_string());
            return false;
        };
        self.toggle_task_on_line(line)
    }

    /// Toggle the checkbox on one 1-based source line, and write the file.
    ///
    /// `Space` finds the first one in view because the reader has no cursor
    /// to mean "this one". A click does mean this one, so the two share
    /// everything below the choosing.
    pub fn toggle_task_on_line(&mut self, line: usize) -> bool {
        let index = line - 1;
        let before = self.buffers[self.active_view().buffer].text.clone();
        let Some((after, cursor)) = edit::toggle_task_line(&before, index) else {
            self.status_message = Some("no task in view".to_string());
            return false;
        };
        let buffer_index = self.active_view().buffer;
        let cursor_before = Cursor::new(index, 0);
        self.commit_edit(buffer_index, before, after, cursor_before, cursor);
        // This is the one edit made from the reader, where the rendered
        // document is what is on screen: it has to show the ticked box now,
        // not when something else asks for it.
        self.freshen(buffer_index);
        // `commit_edit` reports the write; replace it with the line, which is
        // what the user wants to know after a toggle.
        if self.buffers[buffer_index].named {
            self.save_buffer(buffer_index);
        }
        self.status_message = Some(format!("toggled task on line {line}"));
        true
    }

    // -- sessions -------------------------------------------------------------

    /// Capture the workspace as a session: files, views, cursors and layout.
    ///
    /// The window rectangles are recorded as fractions of the screen, so a
    /// session saved on a wide terminal restores sensibly on a narrow one.
    /// The tree is not replayed literally; the rectangles are enough to
    /// rebuild the same shape.
    pub fn capture_session(&self, width: u16, height: u16) -> Session {
        let area = Rect::new(0, 0, width.max(1), height.max(1));
        let width = f64::from(area.width);
        let height = f64::from(area.height);
        let windows = self
            .tree
            .rects(area)
            .into_iter()
            .map(|(view, rect)| SessionWindow {
                view,
                x: f64::from(rect.x) / width,
                y: f64::from(rect.y) / height,
                width: f64::from(rect.width) / width,
                height: f64::from(rect.height) / height,
            })
            .collect();
        Session {
            files: self
                .buffers
                .iter()
                // Whole, as the next start may be in another folder.
                .map(|buffer| std::path::absolute(&buffer.path).unwrap_or(buffer.path.clone()))
                .collect(),
            views: self
                .views
                .iter()
                .map(|view| SessionView {
                    file: view.buffer,
                    line: view.cursor.line + 1,
                    col: view.cursor.col,
                    scroll: view.scroll,
                    x_scroll: view.x_scroll,
                    wrap: view.wrap,
                })
                .collect(),
            active: self.active,
            windows,
        }
    }

    /// Where a session file lives.
    ///
    /// Under test it is a file of the test run's own. The mouse fuzz clicks
    /// every row of the File menu, and until milestone 20 its "Save session"
    /// and "Clear session" were the user's: running the tests replaced the
    /// session saved on that machine with one naming files in /tmp.
    pub fn session_path() -> Option<PathBuf> {
        if cfg!(test) {
            let name = format!("emi-test-session-{}.toml", std::process::id());
            return Some(std::env::temp_dir().join(name));
        }
        config::session_path()
    }

    /// Write the current workspace to the session file.
    pub fn save_session(&mut self, width: u16, height: u16) -> bool {
        let Some(path) = Self::session_path() else {
            self.status_message = Some("no session location".to_string());
            return false;
        };
        let session = self.capture_session(width, height);
        match config::save_session(&session, &path) {
            Ok(()) => {
                self.status_message = Some(
                    if self
                        .buffers
                        .iter()
                        .all(|buffer| buffer.named && !buffer.fresh)
                    {
                        format!("session saved to {}", file_name(&path))
                    } else {
                        "session saved, without the new files that are not saved yet".to_string()
                    },
                );
                true
            }
            Err(err) => {
                self.status_message = Some(err.to_string());
                false
            }
        }
    }

    /// Delete the session file.
    pub fn clear_session(&mut self) -> bool {
        let Some(path) = Self::session_path() else {
            return false;
        };
        match config::clear_session(&path) {
            Ok(()) => {
                self.status_message = Some("session cleared".to_string());
                true
            }
            Err(err) => {
                self.status_message = Some(err.to_string());
                false
            }
        }
    }

    /// Rebuild a workspace from a session.
    ///
    /// Returns the session unchanged when it names nothing openable - a file
    /// deleted since the session was saved is a normal thing to find, not a
    /// reason to refuse to start.
    pub fn restore_session(&mut self, session: Session) -> Vec<String> {
        // One pass: a file either opens, and its buffer is kept, or it is
        // named in the report. Probing with a throwaway open and then opening
        // again would read every file twice and could still disagree with
        // itself if the file went away in between.
        let mut missing = Vec::new();
        let mut opened: Vec<PathBuf> = Vec::new();
        let mut buffers: Vec<Buffer> = Vec::new();
        for path in &session.files {
            match Buffer::open_in(path, &self.root) {
                Ok(buffer) => {
                    opened.push(path.clone());
                    buffers.push(buffer);
                }
                Err(_) => missing.push(file_name(path)),
            }
        }
        if buffers.is_empty() {
            // Nothing in the session is still there, so the workspace the
            // caller already built is the best thing to show.
            return missing;
        }
        // The files that survived, in the session's order, so the mapping
        // below is the only thing that has to know about the ones that did not.
        self.buffers = buffers;
        let remap = |index: usize| -> Option<usize> {
            session
                .files
                .get(index)
                .and_then(|path| opened.iter().position(|candidate| candidate == path))
        };
        self.views.clear();
        // Old view index -> new view index. Windows record view indices, not
        // buffer indices, so they need their own mapping; conflating the two
        // silently collapses a multi-window session to a single pane.
        let mut view_remap: Vec<Option<usize>> = vec![None; session.views.len()];
        for (old_index, view) in session.views.iter().enumerate() {
            let Some(file) = remap(view.file) else {
                continue;
            };
            let buffer = &self.buffers[file];
            // The same nominal width a freshly opened view gets: the event
            // loop relayouts every visible window to its real width on the
            // first frame, so this only has to be a sane starting point.
            let mut new_view = View::new(
                file,
                &buffer.doc,
                NOMINAL_WIDTH as usize,
                self.config.tab_width,
            );
            new_view.wrap = view.wrap;
            new_view.scroll = view.scroll;
            new_view.x_scroll = view.x_scroll;
            new_view.cursor = Cursor::new(view.line.saturating_sub(1), view.col);
            view_remap[old_index] = Some(self.views.len());
            self.views.push(new_view);
        }
        if self.views.is_empty() {
            // Every view pointed at a missing file; start on the first file.
            self.views.push(View::new(
                0,
                &self.buffers[0].doc,
                NOMINAL_WIDTH as usize,
                self.config.tab_width,
            ));
        }
        // Rebuild the window tree from the recorded rectangles. The leaf list
        // is already in the depth-first order the rebuild wants, and the
        // rectangles are what say how the tree was shaped.
        let leaves: Vec<(usize, Rect)> = session
            .windows
            .iter()
            .filter_map(|window| {
                // `window.view` is a view index from the saved tree.
                let view = view_remap.get(window.view).copied().flatten()?;
                // Scaled back onto a nominal screen. Only the proportions
                // matter - `from_leaves` reads the shape of the tree out of
                // them and the event loop lays it out at the real size - but
                // they have to be scaled up far enough that two adjacent
                // windows do not round onto the same cell.
                let x = (window.x * f64::from(NOMINAL_WIDTH)).round() as u16;
                let y = (window.y * f64::from(NOMINAL_HEIGHT)).round() as u16;
                let width = ((window.width * f64::from(NOMINAL_WIDTH)).round() as u16).max(1);
                let height = ((window.height * f64::from(NOMINAL_HEIGHT)).round() as u16).max(1);
                Some((view, Rect::new(x, y, width, height)))
            })
            .collect();
        self.tree = if leaves.is_empty() {
            Window::new(self.active.min(self.views.len().saturating_sub(1)))
        } else {
            Window::from_leaves(&leaves)
        };
        // Focus follows the view that had it, through the same mapping the
        // windows used. Matching on the file instead would land on the first
        // view showing it, which is the wrong pane whenever two views share a
        // file - the case splits exist for.
        self.active = view_remap
            .get(session.active)
            .copied()
            .flatten()
            .unwrap_or(0)
            .min(self.views.len().saturating_sub(1));
        // Focus has to land on a leaf; a view held only as a tab is not one.
        if !self.tree.contains(self.active) {
            let mut leaves = Vec::new();
            self.tree.leaves(&mut leaves);
            self.active = leaves.first().copied().unwrap_or(0);
        }
        self.clamp_cursor();
        self.freshen_all();
        missing
    }

    // -- actions the command table performs ---------------------------------

    /// Ask to leave. `force` skips the unsaved-changes question entirely.
    ///
    /// The prompt is raised here rather than at the call site so that `q`,
    /// `:q` and the `:` line all get the same rule.
    pub fn request_quit(&mut self, force: bool) -> bool {
        if force || !self.any_modified() {
            return true;
        }
        self.quit_names = self
            .buffers
            .iter()
            .filter(|buffer| buffer.modified)
            .map(|buffer| file_name(&buffer.path))
            .collect();
        self.quit_save_all = false;
        self.confirm_quit = true;
        false
    }

    /// Rows of content in the focused window, as of the last frame.
    ///
    /// The command table needs a page size, and only the event loop knows the
    /// geometry. Recorded each frame rather than threaded through every call.
    pub fn view_height(&self) -> usize {
        self.view_height.max(1)
    }

    /// Go to the top of the document.
    pub fn scroll_to_top(&mut self) {
        self.active_view_mut().scroll = 0;
    }

    /// Go to the last full screen of the document.
    pub fn scroll_to_bottom(&mut self) {
        let height = self.view_height();
        self.active_view_mut().scroll = self.max_scroll(height);
    }

    /// Turn soft wrap on or off for the focused view.
    pub fn toggle_wrap(&mut self) {
        let wrap = self.active_view().wrap;
        self.active_view_mut().wrap = !wrap;
        self.invalidate_layout();
    }

    /// Collapse or expand the frontmatter block.
    pub fn toggle_frontmatter(&mut self) {
        let collapsed = self.active_view().frontmatter_collapsed;
        self.active_view_mut().frontmatter_collapsed = !collapsed;
        self.invalidate_layout();
    }

    /// Open a menu at its first row; the same letter again closes it.
    pub fn open_menu(&mut self, index: usize) {
        if self.menu.is_some_and(|menu| menu.index == index) {
            self.menu = None;
            return;
        }
        if index < MENUS.len() {
            self.menu = Some(MenuState {
                index,
                selection: 0,
            });
        }
    }

    /// An open menu's rows, with a tick beside each switch that is on.
    pub fn menu_rows(&self, index: usize) -> Vec<ui::MenuRow> {
        let mut rows = menu_rows(index);
        for (at, row) in rows.iter_mut().enumerate() {
            if let ui::MenuRow::Item { check, .. } = row {
                *check = match menu_command(index, at) {
                    Some(Command::ToggleWrap) => Some(self.active_view().wrap),
                    Some(Command::ToggleFrontmatter) => {
                        Some(!self.active_view().frontmatter_collapsed)
                    }
                    Some(Command::Files) => Some(self.files_open),
                    Some(Command::Outline) => Some(self.outline_open),
                    _ => None,
                };
            }
        }
        rows
    }

    /// The rows of the menu bar and the tab bar above the windows: one for
    /// the bar when the config shows it, one for the tabs.
    fn menu_height(&self) -> usize {
        usize::from(self.config.menu)
    }

    /// The rows the tab bar takes: one while some tab is not in a window,
    /// and none while every tab's name is on screen in its window's title
    /// strip already.
    fn tab_height(&self) -> usize {
        usize::from(self.views.len() > self.tree.leaves_len())
    }

    /// Where each part of a screen this size goes.
    fn areas(&self, width: u16, height: u16) -> Areas {
        let top = ((self.menu_height() + self.tab_height()) as u16).min(height);
        // The status bar, wherever it leaves a row for a window.
        let status_h = u16::from(height >= top + 2);
        let body = height - top - status_h;
        // A panel at either end, behind a divider.
        let panel_w = (width / 4).clamp(12, 40);
        let body = Rect::new(0, top, width, body);
        let mut areas = Areas {
            tree: body,
            dividers: Vec::new(),
            files: None,
            headings: None,
            status: Rect::new(0, height - status_h, width, status_h),
        };
        let [left, right] = self.panels_shown(width);
        if let Some(panel) = left {
            *areas.of(panel) = Some(Rect {
                width: panel_w,
                ..body
            });
            areas.dividers.push(Rect {
                x: panel_w,
                width: 1,
                ..body
            });
            areas.tree.x += panel_w + 1;
            areas.tree.width -= panel_w + 1;
        }
        if let Some(panel) = right {
            *areas.of(panel) = Some(Rect {
                x: width - panel_w,
                width: panel_w,
                ..body
            });
            areas.dividers.push(Rect {
                x: width - panel_w - 1,
                width: 1,
                ..body
            });
            areas.tree.width -= panel_w + 1;
        }
        areas
    }

    /// The heading the focused view is reading: the last one at or above the
    /// top of the window, which is what the outline marks while the keys
    /// are the document's.
    pub fn current_heading(&self) -> Option<usize> {
        let view = self.active_view();
        let headings = &self.buffers[view.buffer].doc.headings;
        if view.mode.is_edit() {
            // The one the cursor is under: that is the place being worked on.
            return headings
                .iter()
                .rposition(|heading| heading.source_line <= view.cursor.line + 1)
                .or_else(|| (!headings.is_empty()).then_some(0));
        }
        let mut current = None;
        for (index, heading) in headings.iter().enumerate() {
            match view.layout.display_row_for_logical(heading.row_index) {
                Some(row) if row <= view.scroll => current = Some(index),
                Some(_) => break,
                None => {}
            }
        }
        current.or_else(|| (!headings.is_empty()).then_some(0))
    }

    /// Switch theme for this session. The config file is not rewritten; the
    /// change is reported so the user can put it there if they want it kept.
    pub fn set_theme(&mut self, theme: ThemeName) {
        let depth = self.theme.depth();
        self.theme = Theme::new(theme, depth);
        self.config.theme = theme;
        self.status_message = Some(format!("theme: {}", theme.label()));
    }

    // -- the save model ---------------------------------------------------------

    /// Write the focused buffer to its file.
    ///
    /// The save is explicit: nothing here runs because an edit happened. The
    /// buffer's `saved` text is updated to what was written, which is what
    /// clears the modified marker, and the history is left alone so an undo
    /// after a save still walks the same steps.
    pub fn save_active(&mut self) -> bool {
        let buffer_index = self.active_view().buffer;
        self.save_buffer(buffer_index)
    }

    /// Write `buffer_index` to its file. A new file has none yet, so saving
    /// it opens the Save As box instead, and nothing has been written when
    /// this returns.
    pub fn save_buffer(&mut self, buffer_index: usize) -> bool {
        if !self.buffers[buffer_index].named {
            self.open_save_as_for(buffer_index);
            return false;
        }
        let text = self.buffers[buffer_index].text.clone();
        let path = self.buffers[buffer_index].path.clone();
        let written = if self.buffers[buffer_index].fresh {
            // Something may have put a file there since, and it is not ours.
            write_new(&path, &text)
        } else {
            std::fs::write(&path, &text)
        };
        if let Err(err) = written {
            self.status_message = Some(if err.kind() == io::ErrorKind::AlreadyExists {
                format!(
                    "{} is there now: F12 saves by another name",
                    file_name(&path)
                )
            } else {
                format!("cannot write {}: {err}", path.display())
            });
            return false;
        }
        if self.buffers[buffer_index].fresh {
            let buffer = &mut self.buffers[buffer_index];
            buffer.fresh = false;
            buffer.key = std::fs::canonicalize(&path).unwrap_or(path.clone());
        }
        self.buffers[buffer_index].saved = text;
        self.buffers[buffer_index].sync_modified();
        self.status_message = Some(format!("wrote {}", file_name(&path)));
        true
    }

    /// Open the Save As box on the focused file.
    pub fn open_save_as(&mut self) {
        self.open_save_as_for(self.active_view().buffer);
    }

    fn open_save_as_for(&mut self, buffer: usize) {
        let path = &self.buffers[buffer].path;
        let full = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        self.save_as = Some(SaveAs {
            buffer,
            line: Line::new(full.display().to_string()),
            replacing: None,
            quitting: false,
        });
    }

    /// `Enter` in the Save As box. Returns whether the file was written; if
    /// not, the box is still open, with a question or the reason.
    fn save_as_enter(&mut self) -> bool {
        let Some(state) = &self.save_as else {
            return false;
        };
        let buffer = state.buffer;
        let typed = state.line.text().trim();
        let replace = state.replacing.is_some();
        let current = std::path::absolute(&self.buffers[buffer].path)
            .unwrap_or_else(|_| self.buffers[buffer].path.clone());
        let path = match resolve_typed(typed, &current) {
            Ok(path) => path,
            Err(why) => {
                self.status_message = Some(why);
                return false;
            }
        };
        let key = file_key(&path);
        // A file that turned up under a new one's name is not its own.
        let own = self.buffers[buffer].key == key && !self.buffers[buffer].fresh;
        let mut others = self.buffers.iter().enumerate();
        if others.any(|(index, other)| index != buffer && other.key == key) {
            self.status_message = Some(format!("{} is open in another tab", file_name(&path)));
            return false;
        }
        let text = self.buffers[buffer].text.clone();
        let written = if own || replace {
            std::fs::write(&path, &text)
        } else {
            write_new(&path, &text)
        };
        if let Err(err) = written {
            if err.kind() == io::ErrorKind::AlreadyExists {
                if let Some(state) = &mut self.save_as {
                    state.replacing = Some(path);
                }
                return false;
            }
            self.status_message = Some(format!("cannot write it: {err}"));
            if let Some(state) = &mut self.save_as {
                state.replacing = None;
            }
            return false;
        }
        self.save_as = None;
        self.status_message = Some(format!("wrote {}", path.display()));
        let saved = &mut self.buffers[buffer];
        saved.key = std::fs::canonicalize(&path).unwrap_or(key);
        saved.path = path;
        (saved.named, saved.fresh) = (true, false);
        saved.saved = text;
        saved.sync_modified();
        // Its links, embeds and pictures are looked for from its folder,
        // which may be another one now.
        saved.stale = true;
        self.freshen(buffer);
        true
    }

    /// Write every named buffer that holds unsaved edits, then ask for the
    /// name of the first that has none. Used by the quit path,
    /// where losing a session's work is the worst outcome available.
    pub fn save_all_modified(&mut self) -> bool {
        let targets: Vec<usize> = self
            .buffers
            .iter()
            .enumerate()
            .filter(|(_, buffer)| buffer.modified)
            .map(|(index, _)| index)
            .collect();
        let (named, new): (Vec<usize>, Vec<usize>) = targets
            .into_iter()
            .partition(|index| self.buffers[*index].named);
        let mut all_ok = true;
        for index in named {
            all_ok &= self.save_buffer(index);
        }
        if all_ok && let Some(&index) = new.first() {
            self.open_save_as_for(index);
            return false;
        }
        all_ok
    }

    /// Whether any buffer in the workspace holds unsaved edits.
    pub fn any_modified(&self) -> bool {
        self.buffers.iter().any(|buffer| buffer.modified)
    }

    /// Whether the focused view is showing the editor rather than the
    /// rendered document.
    pub fn is_editing(&self) -> bool {
        self.active_view().mode.is_edit()
    }

    /// Pull the focused view's cursor back inside its buffer.
    pub fn clamp_cursor(&mut self) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let text = &self.buffers[buffer_index].text;
        let view = &mut self.views[index];
        view.cursor = view.cursor.clamp(text);
    }

    /// Bring a buffer's rendered document and reader layouts up
    /// to date with its text, if an edit has left them behind.
    fn freshen(&mut self, buffer_index: usize) {
        if !self.buffers[buffer_index].stale {
            return;
        }
        {
            let buffer = &mut self.buffers[buffer_index];
            buffer.doc = md::render_in(&buffer.text, Some(buffer.embeds()));
            buffer.stale = false;
        }
        for view in self
            .views
            .iter_mut()
            .filter(|view| view.buffer == buffer_index)
        {
            // The rendered layout describes the old document; the next
            // relayout rebuilds it from the new one.
            view.invalidate_layout();
        }
    }

    /// Freshen every buffer the coming frame will read the rendered document
    /// of: one shown in a reader view, or any at all while an overlay is up,
    /// since the overlays are the reader's and read it too.
    ///
    /// Called once at the top of each frame, before the layouts are rebuilt.
    /// A buffer only ever shown in the editor is never freshened by this,
    /// which is the whole saving.
    fn freshen_for_frame(&mut self) {
        let overlay = self.overlay_open();
        let wanted: Vec<usize> = (0..self.buffers.len())
            .filter(|&index| self.buffers[index].stale)
            .filter(|&index| {
                overlay
                    || self
                        .views
                        .iter()
                        .any(|view| view.buffer == index && view.mode == Mode::Reading)
            })
            .collect();
        for index in wanted {
            self.freshen(index);
        }
    }

    /// Apply one source edit to the focused view's buffer and re-derive
    /// everything downstream of it.
    ///
    /// `f` is given the buffer's text and the view's cursor and returns the
    /// new text and the cursor's new home. An edit that changes nothing (a
    /// backspace at the start of the file, say) leaves the buffer untouched and
    /// does not set the modified flag.
    fn apply_edit(&mut self, f: impl FnOnce(&str, Cursor) -> (String, Cursor)) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let before = self.buffers[buffer_index].text.clone();
        let cursor_before = self.views[index].cursor;
        let (after, cursor_after) = f(&before, cursor_before);
        if after == before {
            return;
        }
        self.commit_edit(buffer_index, before, after, cursor_before, cursor_after);
    }

    /// Write an edited buffer back into the workspace: record the step in the
    /// history, mark the buffer modified, and re-derive everything downstream.
    fn commit_edit(
        &mut self,
        buffer_index: usize,
        before: String,
        after: String,
        cursor_before: Cursor,
        cursor_after: Cursor,
    ) {
        self.buffers[buffer_index]
            .history
            .push(before, cursor_before, after.clone(), cursor_after);
        self.buffers[buffer_index].text = after;
        self.buffers[buffer_index].sync_modified();
        self.buffers[buffer_index].stale = true;
        self.views[self.active].goal_col = None;
        self.views[self.active].cursor = cursor_after;
        self.settle_views(buffer_index);
    }

    /// Pull every view of a buffer back inside its text after the text
    /// changed under them: a second window on the file keeps its own
    /// cursor and anchor, and an edit or an undo in the first can leave
    /// them past the end. An anchor that lands on the cursor is no
    /// selection and is dropped. Found by the milestone 17 fuzz.
    fn settle_views(&mut self, buffer_index: usize) {
        let text = self.buffers[buffer_index].text.clone();
        for view in self
            .views
            .iter_mut()
            .filter(|view| view.buffer == buffer_index)
        {
            view.cursor = view.cursor.clamp(&text);
            view.anchor = view
                .anchor
                .map(|anchor| anchor.clamp(&text))
                .filter(|anchor| *anchor != view.cursor);
        }
    }

    /// Walk the focused buffer's history back one step.
    pub fn undo(&mut self) -> bool {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let cursor = self.views[index].cursor;
        let Some((text, restored)) = self.buffers[buffer_index].history.undo() else {
            self.status_message = Some("nothing to undo".to_string());
            return false;
        };
        self.restore(buffer_index, text, cursor, restored);
        self.status_message = Some(format!(
            "undo  {} step(s) left",
            self.buffers[buffer_index].history.len()
        ));
        true
    }

    /// Walk the focused buffer's history forward one step.
    pub fn redo(&mut self) -> bool {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let cursor = self.views[index].cursor;
        let Some((text, restored)) = self.buffers[buffer_index].history.redo() else {
            self.status_message = Some("nothing to redo".to_string());
            return false;
        };
        self.restore(buffer_index, text, cursor, restored);
        self.status_message = Some("redo".to_string());
        true
    }

    /// Put a history state back into the buffer without recording a new step.
    ///
    /// Undo and redo deliberately go through here rather than [`App::apply_edit`]:
    /// a walk through the history is not itself an edit, so it must not push a
    /// step and must not clear the redo that is about to be walked.
    fn restore(
        &mut self,
        buffer_index: usize,
        text: String,
        _cursor_before: Cursor,
        cursor_after: Cursor,
    ) {
        self.buffers[buffer_index].text = text;
        // Modified is a fact about the bytes: undoing every step back to the
        // text the file was opened with makes the buffer clean again.
        self.buffers[buffer_index].sync_modified();
        self.buffers[buffer_index].stale = true;
        self.views[self.active].goal_col = None;
        self.views[self.active].cursor = cursor_after;
        // The selection was over the text that just changed; nothing it
        // covered is still what it covered. Every editor drops it here.
        self.views[self.active].anchor = None;
        self.clamp_cursor();
        self.settle_views(buffer_index);
    }

    /// Type one character at the cursor.
    pub fn insert_char(&mut self, ch: char) {
        self.insert_over_selection(&ch.to_string());
    }

    /// `Enter`: in a list the next item, or the end of the list; a line break
    /// anywhere else.
    pub fn insert_newline(&mut self) {
        let selected = self
            .selection_range()
            .is_some_and(|range| !range.is_empty());
        let next = if selected {
            None
        } else {
            lists::enter(&self.active_buffer().text, self.active_view().cursor)
        };
        match next {
            Some(next) => {
                self.clear_selection();
                self.apply_edit(|_, _| next);
            }
            None => self.insert_over_selection("\n"),
        }
    }

    pub fn insert_tab(&mut self) {
        self.insert_over_selection("\t");
    }

    /// Backspace deletes the selection when there is one, else the
    /// character before the cursor.
    pub fn backspace(&mut self) {
        if !self.delete_selection() {
            self.apply_edit(edit::backspace);
        }
    }

    /// Delete takes the selection when there is one, else the character
    /// under the cursor.
    pub fn delete_forward(&mut self) {
        if !self.delete_selection() {
            self.apply_edit(edit::delete_forward);
        }
    }

    /// Cursor motions, each kept inside the buffer.
    pub fn move_cursor_left(&mut self) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let view = &mut self.views[index];
        view.cursor = edit::move_left(&self.buffers[buffer_index].text, view.cursor);
        view.goal_col = None;
    }

    pub fn move_cursor_right(&mut self) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let view = &mut self.views[index];
        view.cursor = edit::move_right(&self.buffers[buffer_index].text, view.cursor);
        view.goal_col = None;
    }

    /// Move by rows of the screen, so a long line that wraps is gone through
    /// a row at a time. The column aimed for is kept, so moving down past a
    /// short line and back up returns to the one the cursor started in.
    pub fn move_cursor_vertical(&mut self, delta: i32) {
        let cursor = self.active_view().cursor;
        let goal = self.active_view().goal_col;
        let live = self.live();
        let goal = goal.unwrap_or_else(|| live.cell_of(cursor).1);
        let cursor = live.step(cursor, goal, delta);
        let view = self.active_view_mut();
        view.cursor = cursor;
        view.goal_col = Some(goal);
    }

    pub fn move_cursor_line_start(&mut self) {
        let view = self.active_view_mut();
        view.cursor = edit::move_line_start(view.cursor);
        view.goal_col = None;
    }

    pub fn move_cursor_line_end(&mut self) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let view = &mut self.views[index];
        view.cursor = edit::move_line_end(&self.buffers[buffer_index].text, view.cursor);
        view.goal_col = None;
    }

    /// Keep the focused view's cursor on screen: scroll to its row, and with
    /// wrap off pan when the column leaves the pane.
    pub fn ensure_cursor_visible(&mut self, view_height: usize, width: usize) {
        let view_height = view_height.max(1);
        let width = width.max(1);
        self.active_view_mut().pane_width = width;
        let cursor = self.active_view().cursor;
        let (row, col) = self.live().cell_of(cursor);
        let view = self.active_view_mut();
        if row < view.scroll {
            view.scroll = row;
        } else if row >= view.scroll.saturating_add(view_height) {
            view.scroll = row + 1 - view_height;
        }
        if view.wrap {
            view.x_scroll = 0;
        } else if col < view.x_scroll {
            view.x_scroll = col;
        } else if col >= view.x_scroll.saturating_add(width) {
            view.x_scroll = col + 1 - width;
        }
    }

    /// The status line's view of the editor in `index`.
    pub fn edit_status_for(&self, index: usize) -> EditStatus {
        let view = &self.views[index];
        let buffer = &self.buffers[view.buffer];
        let text = &buffer.text;
        let cursor = view.cursor.clamp(text);
        EditStatus {
            // `SELECT` while something is selected, so the status line says
            // what the next keystroke will do to it.
            mode: if self.selection_cursors_for(index).is_some() {
                "SELECT"
            } else {
                view.mode.label()
            },
            line: cursor.line + 1,
            col: cursor.col + 1,
            total_lines: edit::line_count(text),
            x_scroll: view.x_scroll,
        }
    }

    /// The status line's view of the focused editor.
    pub fn edit_status(&self) -> EditStatus {
        self.edit_status_for(self.active)
    }

    // -- links --------------------------------------------------------------

    /// The links of the focused view's document, in document order.
    pub fn active_links(&self) -> &[LinkEntry] {
        &self.buffers[self.views[self.active].buffer].doc.links
    }

    pub fn open_links(&mut self) {
        self.links_open = true;
        self.link_selection = 0;
    }

    fn link_move(&mut self, delta: i32) {
        let len = self.active_links().len();
        if len > 0 {
            self.link_selection =
                (self.link_selection as i32 + delta).rem_euclid(len as i32) as usize;
        }
    }

    /// Follow the selected link: open a file (optionally in a split), copy an
    /// external URL, or offer to create a missing target.
    fn follow_link(&mut self, mode: SplitMode) {
        let Some(link) = self.active_links().get(self.link_selection).cloned() else {
            return;
        };
        self.follow_target(&link.target, mode);
    }

    /// Follow one link target: open a file, copy an external URL, or offer
    /// to create something that is not there yet.
    ///
    /// Taken out of `follow_link` so a click can name its own target instead
    /// of writing it into `link_selection` first and pretending the list was
    /// open.
    fn follow_target(&mut self, target: &str, mode: SplitMode) {
        let current = self.active_buffer().path.clone();
        let root = self.root.clone();
        self.links_open = false;
        match links::resolve(&current, &root, target) {
            Resolution::External(url) => {
                self.copy_to_clipboard(&url);
            }
            Resolution::Anchor => {}
            Resolution::Existing(path) => {
                self.open_link(&path, mode);
            }
            // Started here and not saved yet: it is only not on disk.
            Resolution::Missing(path) if self.view_showing(&path).is_some() => {
                self.open_link(&path, mode);
            }
            Resolution::Missing(path) => {
                self.confirm_create = Some(PendingCreate { path, mode });
            }
        }
    }

    fn open_link(&mut self, path: &Path, mode: SplitMode) {
        let opened = match mode {
            SplitMode::SameView => {
                let width = self.views[self.active].pane_width();
                self.open_path(path, width).map(|_| ())
            }
            SplitMode::Split(direction) => self.open_path_split(path, direction),
        };
        if let Err(why) = opened {
            self.status_message = Some(why);
        }
    }

    /// Create the file awaiting confirmation and open it.
    fn confirm_create_file(&mut self) {
        let Some(pending) = self.confirm_create.take() else {
            return;
        };
        if let Some(parent) = pending.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match write_new(&pending.path, "") {
            Ok(()) => {
                self.status_message = Some(format!("Created {}", file_name(&pending.path)));
                self.open_link(&pending.path, pending.mode);
            }
            // Something else made it while the question was up.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                self.open_link(&pending.path, pending.mode);
            }
            Err(error) => {
                self.status_message = Some(format!("Could not create file: {error}"));
            }
        }
    }

    /// Copy the selected link's raw target to the terminal clipboard.
    fn copy_selected_link(&mut self) {
        let Some(link) = self.active_links().get(self.link_selection) else {
            return;
        };
        let target = link.target.clone();
        self.copy_to_clipboard(&target);
    }

    /// Copy `text` via OSC 52 and report it in the status line.
    fn copy_to_clipboard(&mut self, text: &str) {
        use std::io::Write;
        let sequence = clipboard::osc52(text);
        let mut stdout = std::io::stdout();
        let _ = stdout.write_all(sequence.as_bytes());
        let _ = stdout.flush();
        self.status_message = Some(format!("Copied: {text}"));
    }
}

/// An absolute path, for handing to another program: a converter runs
/// wherever emi was started, and a browser reads its argument as a URL.
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A temp file for the HTML an export converts from, created fresh or not at
/// all. `create_new` rather than `create`: a predictable name in a shared
/// directory is a symlink waiting to be followed, and failing is the right
/// answer to finding one already there.
fn temp_html(pdf_path: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    let stem = pdf_path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| "document".to_string());
    let dir = std::env::temp_dir();
    let pid = std::process::id();
    let mut last = None;
    for attempt in 0..16 {
        let path = dir.join(format!("emi-export-{stem}-{pid}-{attempt}.html"));
        match std::fs::File::create_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) => last = Some(err),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no temporary file available")))
}

/// What a new file is called until it is saved: `untitled.md` in the tree's
/// root, or the first number after it that no file and no buffer has.
fn free_name(root: &Path, buffers: &[Buffer]) -> PathBuf {
    std::iter::once("untitled.md".to_string())
        .chain((2..).map(|n| format!("untitled-{n}.md")))
        .map(|name| root.join(name))
        .find(|path| !path.exists() && !buffers.iter().any(|buffer| buffer.path == *path))
        .expect("some number is free")
}

/// The path typed into the Save As box: `~/` is the home directory, and
/// anything relative is beside `current`, the file being saved. What cannot
/// be a file is refused with the reason.
fn resolve_typed(typed: &str, current: &Path) -> Result<PathBuf, String> {
    if typed.is_empty() {
        return Err("type a file name".to_string());
    }
    let folder = current.parent().unwrap_or(Path::new("/"));
    let path = match typed.strip_prefix("~/") {
        Some(rest) => match std::env::var_os("HOME") {
            Some(home) => PathBuf::from(home).join(rest),
            None => return Err("there is no home directory for ~".to_string()),
        },
        None => folder.join(typed),
    };
    if typed.ends_with('/') || path.is_dir() {
        return Err("that is a folder: add a file name".to_string());
    }
    match path.parent() {
        Some(parent) if parent.is_dir() => Ok(path),
        parent => Err(format!(
            "there is no folder {}",
            parent.unwrap_or(&path).display()
        )),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("(unnamed)")
        .to_string()
}

/// Read one event with nothing drawn, for a terminal with no screen to draw
/// on. Returns whether emi should leave.
///
/// Only quitting is answered, and only when there is nothing unsaved. Every
/// other key needs a screen to show its result on, and the layout is not run
/// at all at this size: a wrapper asked for a zero-column line has nowhere
/// to put a word.
///
/// Quitting with unsaved edits is the one case worth spelling out. The
/// confirmation that normally names the files cannot be shown, so emi does
/// not quit: forcing it would throw the work away on a keystroke the user
/// could not see the consequence of. Resizing the terminal brings the
/// ordinary prompt back, and the files on disk are untouched meanwhile.
fn wait_for_quit(app: &mut App) -> io::Result<bool> {
    let Event::Key(key) = event::read()? else {
        return Ok(false);
    };
    let quitting = matches!(
        key.code,
        KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc
    );
    Ok(quitting && !app.any_modified())
}

/// Give the terminal back: leave the alternate screen and stop raw mode.
///
/// Every error is dropped on purpose. This runs on the way out of a panic as
/// well as a clean exit, and a terminal that will not take one of these is
/// not going to take a complaint about it either.
fn restore_terminal() {
    // The mouse first: a terminal left holding mouse reporting sends escape
    // sequences into whatever runs next, which looks like a possessed shell.
    // Disabling it when it was never enabled is a no-op.
    if wants_keyboard_protocol() {
        let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
    }
    let _ = execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen);
    let _ = disable_raw_mode();
}

/// Whether to ask the terminal for the kitty keyboard protocol, from the
/// environment, the way the pictures are decided.
fn wants_keyboard_protocol() -> bool {
    kitty::keyboard_protocol(|key| std::env::var(key).ok())
}

/// Give the terminal back when the process is killed rather than quitting.
///
/// A signal does not unwind, so neither the drop guard nor the panic hook
/// below sees it: `kill` left emi's terminal in raw mode on the alternate
/// screen, with no echo and nothing on it. `Ctrl-C` is not one of these -
/// raw mode turns off `ISIG`, so the terminal delivers it as a key - but
/// SIGHUP arrives when a terminal window closes and SIGTERM is what every
/// process manager sends.
///
/// The restoring happens on a thread, not in the handler. A handler may only
/// call async-signal-safe functions, and putting the terminal back means
/// writing an escape sequence (which allocates) and a `tcsetattr` behind
/// crossterm's own mutex (which can deadlock against the main thread holding
/// it). signal_hook's iterator keeps all of that off the handler, which does
/// nothing but write a byte to a pipe.
///
/// It costs no new crates: crossterm already depends on this version of
/// signal-hook for its own event reading, so the dependency tree is the one
/// emi already had.
#[cfg(unix)]
fn watch_for_signals() -> io::Result<()> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM};
    use signal_hook::iterator::Signals;

    let mut signals = Signals::new([SIGHUP, SIGINT, SIGQUIT, SIGTERM])?;
    std::thread::spawn(move || {
        if let Some(signal) = signals.forever().next() {
            restore_terminal();
            // 128 plus the signal number is what a shell reports for a
            // process killed by one, and what a script reading `$?` expects.
            // Unsaved edits are lost, which is what being killed means;
            // writing files on the way out would be a surprise of its own.
            std::process::exit(128 + signal);
        }
    });
    Ok(())
}

#[cfg(not(unix))]
fn watch_for_signals() -> io::Result<()> {
    Ok(())
}

/// Restores the terminal when it goes out of scope, however that happens.
///
/// The restore used to be two statements after the event loop, which covered
/// a clean exit and an `io::Error` and nothing else. A panic unwinds straight
/// past them, so any bug in the loop handed the user a terminal with no echo,
/// no line editing and nothing on screen - and the panic message printed into
/// the alternate screen, which is then thrown away. The only way out was to
/// type `reset` blind.
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// Run the full-screen reader, returning only when the user quits.
pub fn run(app: &mut App) -> io::Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    if app.config.mouse {
        // crossterm's capture turns on SGR 1006 among the older encodings,
        // which is what carries a column past 223.
        execute!(stdout, EnableMouseCapture)?;
    }
    // The kitty keyboard protocol, where the terminal has it: every
    // modified key arrives as itself. Without it a terminal's `Shift-F3`
    // is the same bytes as a cursor-position report, and never a key.
    if wants_keyboard_protocol() {
        execute!(
            stdout,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )?;
    }
    // Both, and in this order. The hook runs *before* unwinding starts, so it
    // is what puts the terminal back in time for the default hook to print
    // the panic where the user can read it; the guard covers every other way
    // out of this function, including an `io::Error` from the loop. Running
    // twice is harmless: the second leave and the second disable are no-ops.
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        previous_hook(info);
    }));
    let _guard = TerminalGuard;
    // A failure here is not a reason to refuse to open a file: emi runs
    // without the signal watch, it just cannot tidy up after a kill.
    let _ = watch_for_signals();

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // The theme lives on the app so `:copy ansi` resolves roles through the same
    // table the screen does. The loop needs it mutably borrowed alongside the
    // app, so it takes its own handle rather than re-detecting the depth.
    let theme = app.theme.clone();
    run_loop(&mut terminal, app, &theme)
}

/// Where the parts of the screen below the menu bar and the tabs go.
struct Areas {
    /// The window tree.
    tree: Rect,
    /// The lines between it and the panels.
    dividers: Vec<Rect>,
    /// The panels, while they are on show.
    files: Option<Rect>,
    headings: Option<Rect>,
    /// The status bar; no rows on a screen too short for one.
    status: Rect,
}

impl Areas {
    fn of(&mut self, panel: Panel) -> &mut Option<Rect> {
        match panel {
            Panel::Files => &mut self.files,
            Panel::Headings => &mut self.headings,
        }
    }
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    theme: &Theme,
) -> io::Result<()> {
    loop {
        let size = terminal.size()?;
        // A terminal with no columns or no rows has nowhere to paint, and
        // every rectangle computed below would be a rectangle of nothing:
        // ratatui panics on the first write outside its buffer, which is
        // what emi did. It is not a hypothetical size - a pty starts at 0x0
        // until something sets it, and a multiplexer can report it while
        // detaching. Wait for the next event, which includes the resize that
        // gives us a screen back; keys still work, so `q` still leaves.
        if size.width == 0 || size.height == 0 {
            if wait_for_quit(app)? {
                break;
            }
            continue;
        }
        // The menu bar, if shown, is row 0; the tabs are under it; the
        // windows take the rest, less the status bar.
        let menu_h = app.menu_height();
        let tab_h = app.tab_height();
        let areas = app.areas(size.width, size.height);
        let tree_area = areas.tree;
        let shown = |panel| match panel {
            Panel::Files => areas.files,
            Panel::Headings => areas.headings,
        };
        if let Focus::Panel(panel) = app.focus
            && shown(panel).is_none()
        {
            app.focus = Focus::Document;
        }
        if let Some(area) = areas.files {
            app.sync_files(ui::pane_inner(area).height as usize);
        }
        let file_menu = app.file_menu().map(|menu| {
            let rows = app.files_mut().menu_rows();
            let screen = Rect::new(0, 0, size.width, size.height);
            let area = ui::menu_box_at(screen, menu.at.0, menu.at.1, &rows);
            (menu, rows, area)
        });
        // The open menu's box, from the same arithmetic the mouse uses.
        let menu_titles = menu_titles();
        let menu_open = app.menu.map(|menu| {
            let rows = app.menu_rows(menu.index);
            // The dropdown hangs from row 0 either way: under the bar, or
            // over the tabs when the config has no bar.
            let bar_y = 0;
            let screen = Rect::new(0, 0, size.width, size.height);
            let area = ui::menu_box(screen, bar_y, &menu_titles, menu.index, &rows);
            (menu, rows, area)
        });
        // While the keys are the document's, the outline marks the heading
        // being read; while they are the outline's, it marks its own cursor.
        if app.outline_open
            && !app.is_focused(Panel::Headings)
            && let Some(current) = app.current_heading()
        {
            app.outline_selection = current;
        }
        let (leaf_rects, border_rects) = app.tree.layout(tree_area);

        let active_view_index = app.active;
        // The cell size and the height decide how many rows a picture
        // takes, so they are read before the layouts that reserve them. Read
        // after, the first frame laid out without pictures and the second
        // one with, and a document opened on a picture showed it a key late.
        if app.kitty {
            app.update_cells(cell_size(), tree_area.height as usize);
        }
        // Render whatever this frame is about to read, before the layouts
        // that are built from it.
        app.freshen_for_frame();
        // Keep every visible window's layout and scroll valid at its size.
        for &(view_index, area) in &leaf_rects {
            // The layout is built at the content's width and the scroll
            // clamped to its height.
            let inner = ui::pane_inner(area);
            app.relayout_view(view_index, inner.width as usize);
            app.clamp_view_scroll(view_index, inner.height as usize);
        }
        // In the editor the cursor must stay on screen.
        if app.is_editing()
            && let Some(&(_, area)) = leaf_rects
                .iter()
                .find(|(view, _)| *view == active_view_index)
        {
            let inner = ui::pane_inner(area);
            app.ensure_cursor_visible(inner.height as usize, inner.width as usize);
        }
        // A view's selection, in source coordinates, for the editor painter.
        let selections: Vec<Option<(Cursor, Cursor)>> = (0..app.views.len())
            .map(|index| app.selection_cursors_for(index))
            .collect();
        let active = app.active;
        let active_area = leaf_rects
            .iter()
            .find(|(view, _)| *view == active)
            .map(|(_, area)| *area)
            .unwrap_or(tree_area);
        let active_content_h = content_height(active_area);
        let overlay_area = over_dividers(active_area, border_rects.iter().chain(&areas.dividers));
        // Recorded so the command table can page by a real height.
        app.view_height = active_content_h;
        app.screen_width = size.width;
        app.screen_height = size.height;
        let tab_names = app.tab_names();
        let search_query: Option<Pattern> = {
            let view = app.active_view();
            if view.search.open {
                view.search.pattern.clone()
            } else {
                None
            }
        };
        // The picker's rows are precomputed so the draw closure only borrows
        // them.
        let picker_query = app
            .picker
            .as_ref()
            .map(|p| p.query.clone())
            .unwrap_or_default();
        let picker_selection = app.picker.as_ref().map_or(0, |p| p.selection);
        let picker_rows: Vec<String> = app
            .picker
            .as_ref()
            .map(|picker| {
                picker
                    .results
                    .iter()
                    .map(|path| {
                        path.strip_prefix(&app.root)
                            .map(|rel| rel.display().to_string())
                            .unwrap_or_else(|_| path.display().to_string())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let file_search_rows: Vec<String> = app
            .file_search
            .as_ref()
            .map(|state| {
                state
                    .hits
                    .iter()
                    .map(|hit| {
                        let rel = hit
                            .path
                            .strip_prefix(&app.root)
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|_| hit.path.display().to_string());
                        format!("{rel}:{}  {}", hit.line, hit.text)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let link_rows: Vec<(String, Role)> = app
            .active_links()
            .iter()
            .map(|link| {
                let arrow = if links::is_external(&link.target) {
                    "↗"
                } else {
                    "→"
                };
                let text = if link.text.is_empty() || link.text == link.target {
                    format!("{arrow}  {}", link.target)
                } else {
                    format!("{}  {arrow}  {}", link.text, link.target)
                };
                (text, Role::LinkItem)
            })
            .collect();
        let link_selection = app.link_selection;
        let replace_title = app.replace.as_ref().map(|state| {
            let find = if state.field == ReplaceField::Find {
                format!("[find: {}]", state.find)
            } else {
                format!("find: {}", state.find)
            };
            let replace = if state.field == ReplaceField::Replace {
                format!("[replace: {}]", state.replace)
            } else {
                format!("replace: {}", state.replace)
            };
            format!("{find}  {replace}")
        });
        let replace_selection = app.replace.as_ref().map_or(0, |state| state.selection);
        let replace_rows: Vec<(String, Role)> = app
            .replace
            .as_ref()
            .map(|state| {
                state
                    .hits
                    .iter()
                    .map(|hit| {
                        let rel = app.buffers[hit.buffer]
                            .path
                            .strip_prefix(&app.root)
                            .map(|path| path.display().to_string())
                            .unwrap_or_else(|_| app.buffers[hit.buffer].path.display().to_string());
                        let tick = if hit.checked { 'x' } else { ' ' };
                        (
                            format!("[{tick}] {rel}:{}  {}", hit.occurrence.line, hit.snippet),
                            Role::Picker,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let status_message = app.status_message.clone();
        // While an overlay is up the message sits in the overlay's bottom
        // edge, where the eye is; otherwise it is the status bar's.
        let status_hint = status_message.as_deref().unwrap_or("");
        let bar_message = status_message.as_deref().filter(|_| !app.overlay_open());
        let status = app.edit_status_for(active);
        let (mode, detail) = if let Some((mode, hints)) = app.panel_status() {
            (mode, hints.to_string())
        } else if app.is_editing() {
            (status.mode, ui::edit_status_text(&status))
        } else {
            let view = app.active_view();
            let height = active_content_h;
            let place =
                ui::status_text(&view.layout, view.scroll, view.x_scroll, view.wrap, height);
            ("READ", place)
        };
        // A line being typed and a question take the whole bar.
        let prompt = confirm_line(app)
            .or_else(|| app.command.map(|_| format!(":{}", app.command_text)))
            .or_else(|| {
                let search = &app.active_view().search;
                let here = app.focus == Focus::Document;
                (here && search.open).then(|| search_line(search))
            });

        let views = &app.views;
        let buffers = &app.buffers;
        // The help window is centered on the whole screen, not in a pane,
        // and the dispatcher needs to know how much of the text it shows.
        let help_pages = help_pages();
        let help_box = ui::help_box(Rect::new(0, 0, size.width, size.height), &help_pages);
        app.help_rows = help_box.height.saturating_sub(ui::HELP_FRAME_ROWS) as usize;
        terminal.draw(|frame| {
            if tab_h > 0 {
                let tab_area = Rect::new(0, menu_h as u16, size.width, tab_h as u16);
                paint_tabs(
                    theme,
                    tab_area,
                    &tab_names,
                    active,
                    frame.buffer_mut(),
                    None,
                );
            }

            if let Some(area) = areas.files {
                app.paint_files(theme, area, frame.buffer_mut());
            }
            if let Some(panel_area) = areas.headings {
                let headings = &buffers[views[active].buffer].doc.headings;
                paint_outline(
                    theme,
                    panel_area,
                    headings,
                    app.outline_selection,
                    "Headings",
                    app.is_focused(Panel::Headings),
                    frame.buffer_mut(),
                    None,
                );
            }

            for &area in border_rects.iter().chain(&areas.dividers) {
                ui::paint_divider(theme, area, frame.buffer_mut(), None);
            }
            for &(view_index, area) in &leaf_rects {
                let view = &views[view_index];
                let buffer = &buffers[view.buffer];
                let layout = Layout::of(view.pane_rows(view.scroll, area.height as usize));
                let focused = view_index == active && app.focus == Focus::Document;
                let title = ui::pane_title(&buffer.path, buffer.modified);
                let content_area =
                    ui::paint_pane(theme, area, &title, focused, frame.buffer_mut(), None);
                paint(
                    &layout,
                    theme,
                    content_area,
                    0,
                    view.x_scroll,
                    search_query.as_ref(),
                    frame.buffer_mut(),
                    None,
                );
                if let Some(live) = view.live.as_ref().filter(|_| view.mode.is_edit()) {
                    ui::paint_editing(
                        theme,
                        content_area,
                        live,
                        (view.scroll, view.x_scroll),
                        view.cursor,
                        selections[view_index],
                        frame.buffer_mut(),
                        None,
                    );
                }
            }

            // Overlays cover the focused window.
            let active_view = &views[active];
            let active_buffer = &buffers[active_view.buffer];
            if app.picker.is_some() {
                paint_picker(
                    theme,
                    overlay_area,
                    &picker_query,
                    "type to filter files…",
                    &picker_rows,
                    picker_selection,
                    status_hint,
                    frame.buffer_mut(),
                    None,
                );
            } else if let Some(state) = &app.file_search {
                paint_picker(
                    theme,
                    overlay_area,
                    &state.query,
                    "type to search files…",
                    &file_search_rows,
                    state.selection,
                    status_hint,
                    frame.buffer_mut(),
                    None,
                );
            } else if let Some(title) = &replace_title {
                paint_list_overlay(
                    theme,
                    overlay_area,
                    title,
                    &replace_rows,
                    replace_selection,
                    Role::PickerActive,
                    status_hint,
                    frame.buffer_mut(),
                    None,
                );
            } else if app.links_open {
                paint_list_overlay(
                    theme,
                    overlay_area,
                    "Links",
                    &link_rows,
                    link_selection,
                    Role::LinkActive,
                    status_hint,
                    frame.buffer_mut(),
                    None,
                );
            } else if app.help_open {
                paint_help(
                    theme,
                    help_box,
                    &help_pages,
                    app.help_page,
                    app.help_scroll,
                    status_hint,
                    frame.buffer_mut(),
                    None,
                );
            } else if app.stats_open {
                paint_stats(
                    theme,
                    overlay_area,
                    &app.stats,
                    &active_buffer.path.display().to_string(),
                    status_hint,
                    frame.buffer_mut(),
                    None,
                );
            }

            let name = match app.focus {
                Focus::Panel(Panel::Files) => app.selected_file_name(),
                _ => ui::pane_title(&active_buffer.path, active_buffer.modified),
            };
            let bar = ui::StatusBar {
                mode,
                role: match app.focus {
                    Focus::Panel(_) => Role::ModePanel,
                    Focus::Document if active_view.mode.is_edit() => Role::ModeEdit,
                    Focus::Document => Role::ModeRead,
                },
                name: &name,
                message: bar_message,
                detail: &detail,
            };
            ui::paint_status_bar(theme, areas.status, &bar, frame.buffer_mut(), None);
            if let Some(prompt) = &prompt {
                let last_row = Rect::new(0, size.height - 1, size.width, 1);
                paint_prompt(theme, last_row, prompt, frame.buffer_mut(), None);
            }

            if let Some(state) = &app.save_as {
                ui::paint_save_as(
                    theme,
                    ui::save_as_box(Rect::new(0, 0, size.width, size.height)),
                    &state.line,
                    state.replacing.as_deref(),
                    status_hint,
                    frame.buffer_mut(),
                    None,
                );
            }

            // The menu bar, and an open menu over everything.
            if menu_h > 0 {
                ui::paint_menu_bar(
                    theme,
                    Rect::new(0, 0, size.width, 1),
                    &menu_titles,
                    app.menu.map(|menu| menu.index),
                    frame.buffer_mut(),
                    None,
                );
            }
            if let Some((menu, rows, area)) = &menu_open {
                ui::paint_menu(theme, *area, rows, menu.selection, frame.buffer_mut(), None);
            }
            if let Some((menu, rows, area)) = &file_menu {
                ui::paint_menu(theme, *area, rows, menu.selection, frame.buffer_mut(), None);
            }
        })?;

        if app.kitty {
            let bytes = app.image_bytes(&leaf_rects);
            if !bytes.is_empty() {
                let mut stdout = io::stdout();
                io::Write::write_all(&mut stdout, &bytes)?;
                io::Write::flush(&mut stdout)?;
            }
        }

        let frame = Frame {
            width: size.width,
            tree: tree_area,
            leaves: &leaf_rects,
            borders: &border_rects,
            files: areas.files,
            headings: areas.headings,
            file_menu: file_menu.as_ref().map(|(_, _, area)| *area),
            menu: menu_open.as_ref().map(|(_, _, area)| *area),
            overlay: app.overlay_box(overlay_area, help_box),
        };
        // A text drag held past the pane's edge scrolls on by itself: a
        // terminal reports a drag only while the pointer moves, so while
        // one is held there the loop waits a tick instead of blocking and
        // applies the pointer's last position again when nothing arrived.
        if matches!(
            app.drag,
            Some(Drag::Text {
                pointer: Some(_),
                ..
            })
        ) && !event::poll(DRAG_TICK)?
        {
            drag_tick(app, &frame);
            continue;
        }
        match event::read()? {
            Event::Key(key) => {
                // A transient message lasts until the next key.
                app.status_message = None;
                let quit = dispatch(app, key.code, key.modifiers, active_content_h);
                if quit {
                    break;
                }
            }
            Event::Mouse(mouse) => {
                app.status_message = None;
                if dispatch_mouse(app, mouse, &frame) {
                    break;
                }
            }
            Event::Resize(..) => {}
            _ => {}
        }
    }
    Ok(())
}

/// How many rows one notch of the wheel moves. Three is the convention every
/// terminal application has settled on, and it is not configurable here
/// because a terminal's own wheel acceleration already varies.
const WHEEL_STEP: usize = 3;

/// Where everything was on the frame the mouse event arrived against.
///
/// A mouse event means nothing without the geometry it happened on, and
/// passing six positional arguments for it was worse than naming them.
struct Frame<'a> {
    /// The whole screen's width, which is the tab bar's.
    width: u16,
    /// The area the window tree is laid out in.
    tree: Rect,
    leaves: &'a [(usize, Rect)],
    borders: &'a [Rect],
    /// The panels, while they are on show.
    files: Option<Rect>,
    headings: Option<Rect>,
    /// The box of the menu on a file, while it is open.
    file_menu: Option<Rect>,
    /// The open menu's box, while one is.
    menu: Option<Rect>,
    /// The open overlay's box, while one is: the focused window for the
    /// lists and the stats, `help_box` for the help.
    overlay: Option<Rect>,
}

/// Route a mouse event. Returns whether emi should quit: a mouse can, by
/// running `quit` or the last window's `close` from a menu. The result
/// was dropped until the milestone 17 fuzz closed the last window from
/// the Window menu and left the loop drawing a workspace with no views.
fn dispatch_mouse(app: &mut App, mouse: MouseEvent, frame: &Frame) -> bool {
    dispatch_mouse_at(app, mouse, frame, Instant::now())
}

/// `dispatch_mouse` with the clock as an argument, so a test can decide
/// whether two presses were a double-click.
fn dispatch_mouse_at(app: &mut App, mouse: MouseEvent, frame: &Frame, now: Instant) -> bool {
    let (column, row) = (mouse.column, mouse.row);
    // The Save As box is a question, over even the menu bar.
    if app.save_as.is_some() {
        app.drag = None;
        return false;
    }
    let menu_h = app.menu_height() as u16;
    // The menus are on top of everything. A press on a title opens or
    // closes it, on a row runs it, anywhere else closes the open one.
    if let MouseEventKind::Down(MouseButton::Left) = mouse.kind {
        let titles = menu_titles();
        if row < menu_h
            && let Some(index) = ui::menu_at(&titles, frame.width as usize, column as usize)
        {
            app.open_menu(index);
            return false;
        }
        if let Some(menu) = app.menu {
            if let Some(area) = frame.menu
                && column > area.x
                && column + 1 < area.x + area.width
                && row > area.y
                && row + 1 < area.y + area.height
            {
                let shown = area.height as usize - 2;
                let start = ui::menu_start(MENUS[menu.index].2.len(), menu.selection, shown);
                let index = start + (row - area.y - 1) as usize;
                // A press on a rule is a press that missed: the menu stays.
                if let Some(command) = menu_command(menu.index, index) {
                    app.menu = None;
                    return run_command(app, command);
                }
            } else {
                app.menu = None;
            }
            return false;
        }
    } else if let Some(mut menu) = app.menu {
        // The wheel moves the highlight a row per notch, stopping at the
        // ends as it does over a list; nothing else reaches past a menu.
        let step = |forward| menu_step(menu.index, menu.selection, forward, false);
        match mouse.kind {
            MouseEventKind::ScrollDown => menu.selection = step(true),
            MouseEventKind::ScrollUp => menu.selection = step(false),
            _ => {}
        }
        app.menu = Some(menu);
        return false;
    }
    if let Some(menu) = app.file_menu() {
        file_menu_mouse(app, mouse, menu, frame);
        return false;
    }
    // While an overlay is up the mouse talks to it, as the keys do. The
    // document underneath is not what either is talking to, and a click
    // that moved the focus behind an overlay would be a change with nothing
    // on screen to show it.
    if app.overlay_open() {
        overlay_mouse(app, mouse, frame);
        return false;
    }
    // A press anywhere else leaves the name that was being typed.
    if app.naming_file() && !matches!(mouse.kind, MouseEventKind::Down(_)) {
        return false;
    }
    let over_files = frame.files.filter(|area| within(*area, column, row));
    let entry = over_files.map(ui::pane_inner).and_then(|inner| {
        let at = row.checked_sub(inner.y)?;
        Some(app.files_mut().entry_at(at as usize))
    });
    if app.naming_file() {
        // On the name itself, it goes on being typed.
        if entry == Some(None) {
            return false;
        }
        app.files_mut().naming = None;
    }
    match mouse.kind {
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp if over_files.is_some() => {
            let down = mouse.kind == MouseEventKind::ScrollDown;
            app.scroll_files(down, WHEEL_STEP, over_files.unwrap_or_default());
        }
        MouseEventKind::Down(button @ (MouseButton::Left | MouseButton::Right))
            if over_files.is_some() =>
        {
            let menu_at = (button == MouseButton::Right).then_some((column, row));
            app.click_files(entry.flatten(), menu_at);
        }
        // The wheel scrolls whatever the pointer is over and does not take
        // the focus, which is what a terminal, a browser and an editor all
        // do.
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
            let Some(&(view, area)) = leaf_at(frame.leaves, column, row) else {
                return false;
            };
            let down = mouse.kind == MouseEventKind::ScrollDown;
            app.scroll_view_by(view, down, WHEEL_STEP, content_height(area));
        }
        MouseEventKind::Down(MouseButton::Left) => {
            if row < menu_h {
                return false;
            }
            if row < menu_h + app.tab_height() as u16 {
                if let Some(tab) =
                    ui::tab_at(&app.tab_names(), frame.width as usize, column as usize)
                {
                    app.select_view(tab);
                }
                return false;
            }
            // A press on an outline entry jumps to its heading, and leaves
            // the keys where they were.
            if let Some(panel) = frame.headings
                && column >= panel.x
                && column < panel.x + panel.width
                && row >= panel.y
                && row < panel.y + panel.height
            {
                let inner = ui::pane_inner(panel);
                let avail = inner.height as usize;
                if row >= inner.y && row < inner.y + inner.height && avail > 0 {
                    let len = app.active_buffer().doc.headings.len();
                    let start = ui::outline_start(len, app.outline_selection, avail);
                    let index = start + (row - inner.y) as usize;
                    if index < len {
                        app.jump_to_heading(index);
                    }
                }
                return false;
            }
            // A press on a border takes hold of it. The border is the only
            // thing on screen that is not part of a window, so there is
            // nothing else this could have meant.
            if let Some(index) = border_at(frame.borders, column, row) {
                app.drag = Some(Drag::Border(index));
                return false;
            }
            let Some(&(view, area)) = leaf_at(frame.leaves, column, row) else {
                return false;
            };
            // The focus moves first, so a link opens in the window that was
            // clicked rather than in whichever one happened to be focused.
            app.select_view(view);
            app.focus = Focus::Document;
            // The title strip is the window's and not the document's.
            let inner = ui::pane_inner(area);
            if inner.width == 0 || row < inner.y || row >= inner.bottom() {
                return false;
            }
            if app.views[view].mode.is_edit() {
                // A press in the margin is one at that end of the line.
                let column = column.clamp(inner.x, inner.right() - 1);
                let shift = mouse.modifiers.contains(KeyModifiers::SHIFT);
                let clicks = app.register_click(column, row, now);
                let origin = app.click_in_editor(view, inner, column, row - inner.y, shift, clicks);
                // A `Shift` press extends by character whatever its count.
                let unit = if shift {
                    Unit::Char
                } else {
                    Unit::from_clicks(clicks)
                };
                app.drag = Some(Drag::Text {
                    view,
                    origin,
                    unit,
                    pointer: None,
                });
            } else if column >= inner.x && column < inner.right() {
                app.click_in_document(view, inner, column, row);
            }
        }
        MouseEventKind::Drag(MouseButton::Left) => match app.drag {
            Some(Drag::Border(index)) => {
                app.tree.set_border(frame.tree, index, column);
            }
            Some(Drag::Text {
                view,
                origin,
                unit,
                pointer: _,
            }) => drag_to(app, frame, view, origin, unit, column, row),
            None => {}
        },
        MouseEventKind::Up(MouseButton::Left) => app.drag = None,
        _ => {}
    }
    false
}

/// The mouse while the menu on a file is open: a press on a row does it, a
/// press off the menu closes it, the wheel moves the highlight.
fn file_menu_mouse(app: &mut App, mouse: MouseEvent, menu: panel::FileMenu, frame: &Frame) {
    app.drag = None;
    match mouse.kind {
        MouseEventKind::Down(_) => {
            let area = frame.file_menu.unwrap_or_default();
            if !within(area, mouse.column, mouse.row) {
                app.files_mut().menu = None;
                return;
            }
            let inside = ui::inner(area);
            if mouse.row >= inside.y && mouse.row < inside.bottom() {
                let count = app.files_mut().menu_rows().len();
                let start = ui::menu_start(count, menu.selection, inside.height as usize);
                app.run_file_menu(start + (mouse.row - inside.y) as usize);
            }
        }
        MouseEventKind::ScrollDown => app.files_mut().menu_step(true, false),
        MouseEventKind::ScrollUp => app.files_mut().menu_step(false, false),
        _ => {}
    }
}

/// The mouse while an overlay is up. A press on a list row selects it and a
/// press on the selected row activates it; a press on a help tab opens that
/// page; a press outside the box closes the overlay, as `Esc` would and as
/// a press outside a menu closes the menu; the stats close on any press,
/// as on any key. The wheel moves the list's selection or scrolls the help,
/// wherever the pointer is: the overlay has the keys, so it has the wheel.
/// A confirmation and the `:` line ignore the mouse, because a question
/// needs an answer and a line of text has no rows.
fn overlay_mouse(app: &mut App, mouse: MouseEvent, frame: &Frame) {
    // Including any drag in progress: an overlay opening mid-drag means the
    // border or the text the pointer was holding is no longer on screen.
    app.drag = None;
    if app.command.is_some()
        || app.confirm_quit
        || app.confirm_replace
        || app.confirm_create.is_some()
        || app.delete_question().is_some()
    {
        return;
    }
    let Some(area) = frame.overlay else {
        return;
    };
    let (column, row) = (mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if app.stats_open {
                app.stats_open = false;
                return;
            }
            if app.help_open {
                if !within(area, column, row) {
                    app.help_open = false;
                } else if row == area.y + 1
                    && let Some(page) = ui::help_tab_at(&help_pages(), area, column)
                {
                    app.help_page = page;
                    app.help_scroll = 0;
                }
                return;
            }
            let Some(list) = app.open_list() else {
                return;
            };
            if !within(area, column, row) {
                app.close_list(list);
                return;
            }
            let Some(index) = app.list_row_at(list, area, column, row) else {
                return;
            };
            // A click in the replace list hands the keys to the list, as
            // `Enter` from a field does.
            if list == ListOverlay::Replace {
                app.replace_set_field(ReplaceField::List);
            }
            let (_, selection) = app.list_state(list);
            if index == selection {
                app.activate_list_row(list);
            } else {
                app.set_list_selection(list, index);
            }
        }
        // A drag over a list moves its selection to the row under the
        // pointer, so a press that slides lands where it is released;
        // the release activates nothing, as a release never does.
        MouseEventKind::Drag(MouseButton::Left) => {
            if let Some(list) = app.open_list()
                && let Some(index) = app.list_row_at(list, area, column, row)
            {
                app.set_list_selection(list, index);
            }
        }
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
            let down = mouse.kind == MouseEventKind::ScrollDown;
            if app.help_open {
                app.help_scroll = if down {
                    (app.help_scroll + 1).min(app.help_last_row())
                } else {
                    app.help_scroll.saturating_sub(1)
                };
            } else if let Some(list) = app.open_list() {
                // A row per notch, stopping at the ends: a wheel that jumps
                // from the last row to the first has lost the user, where
                // the arrow keys wrapping is a convenience.
                let (len, selection) = app.list_state(list);
                let next = if down {
                    (selection + 1).min(len.saturating_sub(1))
                } else {
                    selection.saturating_sub(1)
                };
                app.set_list_selection(list, next);
            }
        }
        _ => {}
    }
}

/// Whether the cell is inside the rectangle.
fn within(area: Rect, column: u16, row: u16) -> bool {
    column >= area.x && column < area.x + area.width && row >= area.y && row < area.y + area.height
}

/// The list overlays, in the order the frame paints them, which is the
/// order `overlay_open` reads them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListOverlay {
    Picker,
    FileSearch,
    Replace,
    Links,
}

impl App {
    /// The box the open overlay was painted in, for the mouse: the focused
    /// window for the lists and the stats, the centered box for the help,
    /// nothing for a prompt or a confirmation, which have no rows to hit.
    fn overlay_box(&self, active_area: Rect, help_box: Rect) -> Option<Rect> {
        if self.open_list().is_some() || self.stats_open {
            Some(active_area)
        } else if self.help_open {
            Some(help_box)
        } else {
            None
        }
    }

    /// Which list overlay is on show, if any.
    fn open_list(&self) -> Option<ListOverlay> {
        if self.picker.is_some() {
            Some(ListOverlay::Picker)
        } else if self.file_search.is_some() {
            Some(ListOverlay::FileSearch)
        } else if self.replace.is_some() {
            Some(ListOverlay::Replace)
        } else if self.links_open {
            Some(ListOverlay::Links)
        } else {
            None
        }
    }

    /// The open list's length and selection.
    fn list_state(&self, list: ListOverlay) -> (usize, usize) {
        match list {
            ListOverlay::Picker => self
                .picker
                .as_ref()
                .map_or((0, 0), |picker| (picker.results.len(), picker.selection)),
            ListOverlay::FileSearch => self
                .file_search
                .as_ref()
                .map_or((0, 0), |state| (state.hits.len(), state.selection)),
            ListOverlay::Replace => self
                .replace
                .as_ref()
                .map_or((0, 0), |state| (state.hits.len(), state.selection)),
            ListOverlay::Links => (self.active_links().len(), self.link_selection),
        }
    }

    /// The row of the open list under a screen cell, if the cell is on a
    /// row: the box's edge holds none, and nor does an empty row below the
    /// last. The arithmetic the painter scrolls by.
    fn list_row_at(&self, list: ListOverlay, area: Rect, column: u16, row: u16) -> Option<usize> {
        let inner = ui::inner(area);
        if !within(inner, column, row) {
            return None;
        }
        let (len, selection) = self.list_state(list);
        let index = ui::list_start(selection, inner.height as usize) + (row - inner.y) as usize;
        (index < len).then_some(index)
    }

    /// Select a row of the open list by index, as a click does.
    fn set_list_selection(&mut self, list: ListOverlay, index: usize) {
        match list {
            ListOverlay::Picker => {
                if let Some(picker) = &mut self.picker {
                    picker.selection = index;
                }
            }
            ListOverlay::FileSearch => {
                if let Some(state) = &mut self.file_search {
                    state.selection = index;
                }
            }
            ListOverlay::Replace => {
                if let Some(state) = &mut self.replace {
                    state.selection = index;
                }
            }
            ListOverlay::Links => self.link_selection = index,
        }
    }

    /// What `Enter` does on the open list's selected row, except in the
    /// replace list, where it is what `Space` does: `Enter` there runs the
    /// whole replacement, and no click should.
    fn activate_list_row(&mut self, list: ListOverlay) {
        match list {
            ListOverlay::Picker => self.picker_activate(),
            ListOverlay::FileSearch => self.file_search_activate(),
            ListOverlay::Replace => self.replace_toggle(),
            ListOverlay::Links => self.follow_link(SplitMode::SameView),
        }
    }

    /// What `Esc` does on the open list.
    fn close_list(&mut self, list: ListOverlay) {
        match list {
            ListOverlay::Picker => self.picker = None,
            ListOverlay::FileSearch => self.file_search = None,
            ListOverlay::Replace => self.replace = None,
            ListOverlay::Links => self.links_open = false,
        }
    }

    /// The furthest row the help can scroll to on its page: as far as the
    /// last page of rows, not the last row. Before the window has been
    /// drawn once there is no page height, and the last row will do.
    fn help_last_row(&self) -> usize {
        let pages = help_pages();
        let screen = Rect::new(0, 0, self.screen_width, self.screen_height);
        let text_w = ui::help_text_width(ui::help_box(screen, &pages));
        pages
            .get(self.help_page)
            .map_or(0, |page| page.wrapped(text_w).len())
            .saturating_sub(self.help_rows.max(1))
    }
}

/// A text drag reaching `column`, `row`: from a drag report, or from a tick
/// while the pointer stands past the pane's edge.
///
/// A key between the press and now may have closed the window or moved
/// the focus; the drag was over the window it focused and goes with it.
fn drag_to(
    app: &mut App,
    frame: &Frame,
    view: usize,
    origin: Cursor,
    unit: Unit,
    column: u16,
    row: u16,
) {
    let area = frame.leaves.iter().find(|(index, _)| *index == view);
    match area {
        Some(&(_, area)) if app.active == view && app.views[view].mode.is_edit() => {
            let inner = ui::pane_inner(area);
            app.drag_text(view, origin, unit, inner, column, row);
            // Past the top or bottom edge the drag goes on by itself: the
            // loop ticks on the pointer while it is held there.
            let outside = row < inner.y || row >= inner.y + inner.height;
            app.drag = Some(Drag::Text {
                view,
                origin,
                unit,
                pointer: outside.then_some((column, row)),
            });
        }
        _ => app.drag = None,
    }
}

/// One tick of a text drag held past the pane's edge. The pointer has not
/// moved, so the terminal has sent nothing; applying its last position
/// again scrolls one more row, as a drag report there would.
fn drag_tick(app: &mut App, frame: &Frame) {
    if let Some(Drag::Text {
        view,
        origin,
        unit,
        pointer: Some((column, row)),
    }) = app.drag
    {
        drag_to(app, frame, view, origin, unit, column, row);
    }
}

/// How often a drag held past the edge scrolls: about sixteen rows a
/// second, which is the rate a terminal's own selection rolls at.
const DRAG_TICK: Duration = Duration::from_millis(60);

/// What the left button is holding between a press and its release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drag {
    /// A split border, as an index into the window tree's border list.
    Border(usize),
    /// The text of an editor: the view, the cursor the press left (the
    /// anchor once the pointer moves off it), what the press chose to grow
    /// by, and the pointer's last position while it is above or below the
    /// pane, which is what the event loop ticks on.
    Text {
        view: usize,
        origin: Cursor,
        unit: Unit,
        pointer: Option<(u16, u16)>,
    },
}

/// What a text drag grows the selection by: one click chooses characters,
/// two words, three lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Char,
    Word,
    Line,
}

impl Unit {
    fn from_clicks(clicks: u8) -> Unit {
        match clicks {
            2 => Unit::Word,
            3 => Unit::Line,
            _ => Unit::Char,
        }
    }
}

/// A press, for counting the ones that follow it on the same cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Click {
    pub at: Instant,
    pub column: u16,
    pub row: u16,
    pub count: u8,
}

/// How long after a press a second one on the same cell is a double-click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// The border under a screen position, as an index into the frame's border
/// list.
fn border_at(borders: &[Rect], column: u16, row: u16) -> Option<usize> {
    borders.iter().position(|area| {
        column >= area.x
            && column < area.x + area.width
            && row >= area.y
            && row < area.y + area.height
    })
}

/// The window under a screen position, if any. A click on a split border or
/// on the outline panel is over no window.
fn leaf_at(leaves: &[(usize, Rect)], column: u16, row: u16) -> Option<&(usize, Rect)> {
    leaves.iter().find(|(_, area)| {
        column >= area.x
            && column < area.x + area.width
            && row >= area.y
            && row < area.y + area.height
    })
}

/// Where an overlay on a window goes: over it and over the dividers beside
/// it, which would otherwise double the lines of its box.
fn over_dividers<'a>(window: Rect, dividers: impl Iterator<Item = &'a Rect>) -> Rect {
    dividers
        .filter(|line| line.y <= window.y && line.bottom() >= window.bottom())
        .filter(|line| line.right() == window.x || line.x == window.right())
        .fold(window, |area, line| Rect {
            y: window.y,
            height: window.height,
            ..area.union(*line)
        })
}

/// A window's content rows.
fn content_height(area: Rect) -> usize {
    ui::pane_inner(area).height as usize
}

/// The question waiting for an answer, if there is one.
fn confirm_line(app: &App) -> Option<String> {
    if let Some(question) = app.delete_question() {
        return Some(question.to_string());
    }
    if let Some(pending) = &app.confirm_create {
        Some(format!("Create \"{}\"? (y/n)", pending.path.display()))
    } else if app.confirm_quit {
        Some(format!(
            "{} unsaved: save all and quit (s), quit anyway (q), cancel (Esc)?",
            app.quit_names.join(", ")
        ))
    } else if app.confirm_replace {
        Some(format!(
            "Replace {} occurrence(s) in {} file(s)? (y/n)",
            app.replace_checked_count(),
            app.replace_file_count()
        ))
    } else {
        None
    }
}

/// The text of the in-file search bar: the `/` the reader typed to open it,
/// the query, and the match count once there is one.
///
/// The sigil belongs here rather than in `paint_prompt`, which paints four
/// different lines - a search, a `:` command, a status message and a
/// confirmation - and for a long time put a `/` in front of all of them.
fn search_line(search: &SearchState) -> String {
    let mut line = format!("/{}", search.query);
    if search.pattern.as_ref().is_some_and(Pattern::is_literal) {
        // The query is not a regular expression yet - a `(` without its `)`,
        // a bare `*` - and is being matched as the text it is. Saying so is
        // what tells a reader why `a(b` found something and `a(b)` will not.
        line.push_str("  (literal)");
    }
    if !search.matches.is_empty() {
        line.push_str(&format!(
            "  ({}/{})",
            search.cursor + 1,
            search.matches.len()
        ));
    }
    line
}

/// One terminal cell in pixels, from the terminal's own report of its size
/// in both units. Zero when it reports no pixels, as a pty with nothing
/// behind it does.
fn cell_size() -> (u32, u32) {
    match crossterm::terminal::window_size() {
        Ok(size) if size.columns > 0 && size.rows > 0 && size.width > 0 && size.height > 0 => (
            u32::from(size.width / size.columns),
            u32::from(size.height / size.rows),
        ),
        _ => (0, 0),
    }
}

/// The byte range as text, clamped to the string.
fn slice(text: &str, range: edit::Range) -> String {
    let from = floor_boundary(text, range.from.min(text.len()));
    let to = floor_boundary(text, range.to.min(text.len())).max(from);
    text[from..to].to_string()
}

/// The largest byte offset `<= offset` on a char boundary.
fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut at = offset;
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Order two cursors into (earlier, later).
fn ordered(a: Cursor, b: Cursor) -> (Cursor, Cursor) {
    if (b.line, b.col) < (a.line, a.col) {
        (b, a)
    } else {
        (a, b)
    }
}

fn dispatch(app: &mut App, key: KeyCode, modifiers: KeyModifiers, height: usize) -> bool {
    if app.confirm_create.is_some() || app.confirm_replace || app.confirm_quit {
        return dispatch_confirm(app, key);
    }
    // Before the user's own bindings: a `q` bound to quit is a letter in a
    // file name here.
    if app.save_as.is_some() {
        return dispatch_save_as(app, key, modifiers);
    }
    if app.delete_question().is_some() {
        match key {
            KeyCode::Char('y') | KeyCode::Char('Y') => app.delete_confirmed(),
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                app.files_mut().deleting = None;
            }
            _ => {}
        }
        return false;
    }
    if app.naming_file() {
        panel::dispatch_naming(app, key, modifiers);
        return false;
    }
    if app.file_menu().is_some() {
        panel::dispatch_file_menu(app, key);
        return false;
    }
    // A user's override beats every built-in key, chords included. Checked
    // before anything else so a binding can shadow even the chords emi
    // handles itself, which is the point of being able to rebind them.
    if let Some(command) = rebound_command(app, key, modifiers, app.is_editing()) {
        return run_command(app, command);
    }
    // An open menu is on top of everything and owns the keys.
    if app.menu.is_some() {
        return dispatch_menu(app, key, modifiers);
    }
    // A pending `:` line owns the keyboard until it resolves or is canceled.
    if app.command.is_some() {
        return dispatch_command(app, key, modifiers);
    }
    // An overlay owns the keys it understands; what it does not, the chords
    // that work everywhere still do.
    if app.picker.is_some() {
        return dispatch_picker(app, key, modifiers);
    }
    if app.file_search.is_some() {
        return dispatch_file_search(app, key, modifiers);
    }
    if app.replace.is_some() {
        return dispatch_replace(app, key, modifiers);
    }
    if app.links_open {
        return dispatch_links(app, key, modifiers);
    }
    if app.help_open {
        return dispatch_help(app, key, modifiers);
    }
    if app.stats_open {
        return dispatch_stats(app, key);
    }
    match app.focus {
        Focus::Panel(Panel::Files) => return panel::dispatch_files(app, key, modifiers),
        Focus::Panel(Panel::Headings) => return dispatch_outline(app, key, modifiers),
        Focus::Document => {}
    }
    // The search bar, in the reader or over the editor.
    if app.active_view().search.open {
        return dispatch_search(app, key, modifiers);
    }
    if app.is_editing() {
        return dispatch_editor(app, key, modifiers, height);
    }
    dispatch_reading(app, key, modifiers, height)
}

/// Look up a keybinding override, if the user set one for this mode.
///
/// `editor` selects the editor table over the reader one. Returns `None` when
/// no override applies, and the caller falls through to the built-in keys.
fn rebound_command(
    app: &App,
    code: KeyCode,
    modifiers: KeyModifiers,
    editor: bool,
) -> Option<Command> {
    let bindings = config::lookup(&app.bindings, code, modifiers, editor)?;
    // An override naming a command that no longer exists is ignored rather
    // than fatal: the config was valid when written.
    Command::parse(bindings)
}

/// The chords that mean the same thing wherever they are pressed: in the
/// reader, in the editor, over an overlay. Every dispatcher falls through to
/// this for a key it does not own. Returns the quit flag.
fn global_chord(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let alt = modifiers.contains(KeyModifiers::ALT);
    let shift = modifiers.contains(KeyModifiers::SHIFT);
    let side = match key {
        KeyCode::Left => Some(Side::Left),
        KeyCode::Right => Some(Side::Right),
        KeyCode::Up => Some(Side::Up),
        KeyCode::Down => Some(Side::Down),
        _ => None,
    };
    if ctrl {
        match key {
            KeyCode::Char('q') => return request_quit(app),
            // Ctrl-S saves from anywhere - the reader, an overlay, a prompt.
            KeyCode::Char('s') => {
                app.save_active();
            }
            KeyCode::Char('n') => app.new_file(),
            KeyCode::Char('o') => app.open_picker(),
            KeyCode::Char('g') => app.open_file_search(),
            KeyCode::Char('r') => app.open_replace(),
            KeyCode::Char('t') => app.toggle_outline(),
            KeyCode::Char('l') => app.open_links(),
            KeyCode::Char('e') => app.toggle_mode(),
            // Ctrl-?: `?` under the kitty keyboard protocol, and from a
            // terminal without it the same chord is Ctrl-/, which arrives
            // as the control byte 0x1f, which crossterm calls Ctrl-7.
            KeyCode::Char('?') | KeyCode::Char('/') | KeyCode::Char('7') => app.open_help(),
            KeyCode::Char('w') => return app.close_active(),
            KeyCode::PageDown => app.next_view(),
            KeyCode::PageUp => app.previous_view(),
            _ => {}
        }
        return false;
    }
    if alt {
        if let Some(side) = side {
            if shift {
                app.resize_window(side);
            }
            return false;
        }
        match key {
            KeyCode::Char(digit @ '1'..='9') => {
                let index = digit as usize - '1' as usize;
                app.select_view(index);
            }
            KeyCode::Char('s') => app.split(SplitMode::Split(Direction::Stacked)),
            KeyCode::Char('r') => app.split(SplitMode::Split(Direction::SideBySide)),
            // The menus' letters, which is why frontmatter, split-right
            // and wrap moved off F, V and W in milestone 13.
            KeyCode::Char(letter)
                if let Some(index) = MENUS.iter().position(|(_, m, _)| *m == letter) =>
            {
                app.open_menu(index);
            }
            // Not Ctrl-B: that is the prefix key of the multiplexer emi is
            // run under, and never arrives.
            KeyCode::Char('b') => app.toggle_files(),
            KeyCode::Char('p') => app.swap_panels(),
            // What the palette reached, since milestone 12. None of these
            // is a letter the menu bar will want.
            KeyCode::Char('c') => chord(app, Command::CopySource),
            KeyCode::Char('t') => chord(app, Command::ThemeNext),
            KeyCode::Char('j') => chord(app, Command::FootnoteJump),
            KeyCode::Char('o') => chord(app, Command::KeepOnly),
            KeyCode::Char('0') => chord(app, Command::Equalize),
            _ => {}
        }
        return false;
    }
    match key {
        // Where every terminal program puts its help.
        KeyCode::F(1) => app.open_help(),
        KeyCode::F(2) => app.toggle_mode(),
        KeyCode::F(3) => app.find_next(if shift { -1 } else { 1 }),
        KeyCode::F(4) => chord(app, Command::Stats),
        KeyCode::F(7) => chord(app, Command::ExportHtml),
        KeyCode::F(8) => chord(app, Command::ExportPdf),
        KeyCode::F(9) => chord(app, Command::SaveSession),
        KeyCode::F(10) => app.open_menu(0),
        KeyCode::F(12) => app.open_save_as(),
        _ => {}
    }
    false
}

/// Run a command from a chord. None of these can quit, so the outcome is
/// not worth carrying back.
fn chord(app: &mut App, command: Command) {
    run_command(app, command);
}

/// A cursor movement in the editor. With `Shift` held it grows a selection
/// from wherever the cursor was; without, it drops one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Movement {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    DocumentStart,
    DocumentEnd,
    PageUp,
    PageDown,
}

fn movement_for(key: KeyCode, ctrl: bool, shift: bool) -> Option<Movement> {
    Some(match (key, ctrl) {
        // Only to select by.
        (KeyCode::Left, true) if shift => Movement::WordLeft,
        (KeyCode::Right, true) if shift => Movement::WordRight,
        (KeyCode::Home, true) => Movement::DocumentStart,
        (KeyCode::End, true) => Movement::DocumentEnd,
        (KeyCode::Left, false) => Movement::Left,
        (KeyCode::Right, false) => Movement::Right,
        (KeyCode::Up, false) => Movement::Up,
        (KeyCode::Down, false) => Movement::Down,
        (KeyCode::Home, false) => Movement::LineStart,
        (KeyCode::End, false) => Movement::LineEnd,
        (KeyCode::PageUp, false) => Movement::PageUp,
        (KeyCode::PageDown, false) => Movement::PageDown,
        _ => return None,
    })
}

/// Keys while the editor is up. The editor has one state: typing inserts,
/// the cursor keys move, `Shift` with a cursor key selects, and the chords
/// do what they do in every other editor.
fn dispatch_editor(app: &mut App, key: KeyCode, modifiers: KeyModifiers, height: usize) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let alt = modifiers.contains(KeyModifiers::ALT);
    let shift = modifiers.contains(KeyModifiers::SHIFT);
    if !alt && let Some(movement) = movement_for(key, ctrl, shift) {
        app.move_cursor(movement, shift, height);
        return false;
    }
    if ctrl {
        match key {
            KeyCode::Char('a') => app.select_all(),
            KeyCode::Char('c') => app.copy_selection(),
            KeyCode::Char('x') => app.cut_selection(),
            KeyCode::Char('v') => {
                app.paste();
            }
            KeyCode::Char('k') => app.delete_line(),
            // Ctrl-Z is a key here, not a suspend: raw mode turns off ISIG,
            // so the terminal hands it over like any other chord.
            KeyCode::Char('z') => {
                app.undo();
            }
            KeyCode::Char('y') => {
                app.redo();
            }
            KeyCode::Char('f') => app.open_search(),
            _ => return global_chord(app, key, modifiers),
        }
        return false;
    }
    if alt {
        if key == KeyCode::Char('z') {
            chord(app, Command::ToggleWrap);
            return false;
        }
        return global_chord(app, key, modifiers);
    }
    match key {
        // One editing state means one way out: back to the reader.
        KeyCode::Esc => app.set_mode(Mode::Reading),
        KeyCode::Enter => app.insert_newline(),
        KeyCode::Tab => app.insert_tab(),
        KeyCode::BackTab => app.step_window(-1),
        KeyCode::Backspace => app.backspace(),
        KeyCode::Delete => app.delete_forward(),
        // A typed character is inserted whatever SHIFT says about it: a
        // terminal reports a capital letter as the letter plus SHIFT.
        KeyCode::Char(ch) => app.insert_char(ch),
        _ => return global_chord(app, key, modifiers),
    }
    false
}

/// Keys over the rendered document. Nothing here is a letter: the reader
/// takes no typing, and a letter that did something would be a surprise to
/// anyone who expected a text viewer to behave like one.
fn dispatch_reading(app: &mut App, key: KeyCode, modifiers: KeyModifiers, height: usize) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let alt = modifiers.contains(KeyModifiers::ALT);
    if alt {
        match key {
            KeyCode::Char('z') => {
                let wrap = app.active_view().wrap;
                app.active_view_mut().wrap = !wrap;
                app.invalidate_layout();
            }
            KeyCode::Char('m') => {
                let collapsed = app.active_view().frontmatter_collapsed;
                app.active_view_mut().frontmatter_collapsed = !collapsed;
                app.invalidate_layout();
            }
            KeyCode::Char('i') => {
                app.reveal_image();
            }
            _ => return global_chord(app, key, modifiers),
        }
        return false;
    }
    if ctrl {
        return match key {
            KeyCode::Up => {
                app.step_heading(-1);
                false
            }
            KeyCode::Down => {
                app.step_heading(1);
                false
            }
            KeyCode::Char('f') => {
                app.open_search();
                false
            }
            // The reader has no selection, so copy means the page.
            KeyCode::Char('c') => {
                chord(app, Command::CopyPlain);
                false
            }
            _ => global_chord(app, key, modifiers),
        };
    }
    match key {
        KeyCode::Down => app.scroll_down(),
        KeyCode::Up => app.scroll_up(),
        KeyCode::PageDown => app.scroll_down_by(height),
        KeyCode::PageUp => app.scroll_up_by(height),
        KeyCode::Home => app.active_view_mut().scroll = 0,
        KeyCode::End => {
            let max = app.max_scroll(height);
            app.active_view_mut().scroll = max;
        }
        KeyCode::Left => {
            app.active_view_mut().x_scroll = app.active_view().x_scroll.saturating_sub(1);
        }
        KeyCode::Right => {
            app.active_view_mut().x_scroll = app.active_view().x_scroll.saturating_add(1);
        }
        KeyCode::Tab => app.step_window(1),
        KeyCode::BackTab => app.step_window(-1),
        KeyCode::Enter => app.set_mode(Mode::Edit),
        // Space toggles the first task checkbox on screen. It does not scroll:
        // a key that means one thing with a checkbox in view and another
        // without is worse than a reader without space-to-page.
        KeyCode::Char(' ') => {
            app.toggle_visible_task();
        }
        KeyCode::Char(':') => app.command = Some(Command::Save),
        // Nothing is open, so there is nothing for Esc to close. It does
        // not quit: Ctrl-Q does, and asks.
        KeyCode::Esc => {}
        _ => return global_chord(app, key, modifiers),
    }
    false
}

/// Ask to leave, naming the buffers that still hold edits. Returns the quit
/// flag the event loop wants: true to leave now, false to carry on.
fn request_quit(app: &mut App) -> bool {
    if !app.any_modified() {
        return true;
    }
    app.quit_names = app
        .buffers
        .iter()
        .filter(|buffer| buffer.modified)
        .map(|buffer| file_name(&buffer.path))
        .collect();
    app.quit_save_all = false;
    app.confirm_quit = true;
    false
}

/// Collect and run a `:` command line.
///
/// Returns `true` when the app should quit, so `:q` and `:q!` flow through the
/// same path as the reader's quit key.
fn dispatch_command(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    match key {
        KeyCode::Esc => {
            app.command = None;
            app.command_text.clear();
        }
        KeyCode::Enter => {
            // Parse what was typed, not which command the `:` opened with:
            // the stored value is only a marker that a line is open, and
            // running that instead would make `:z` silently save.
            let text = std::mem::take(&mut app.command_text);
            app.command = None;
            match Command::parse(&text) {
                Some(command) => return run_command(app, command),
                None => app.status_message = Some("not a command".to_string()),
            }
        }
        KeyCode::Backspace => {
            app.command_text.pop();
        }
        KeyCode::Char(ch) if !modifiers.contains(KeyModifiers::CONTROL) => {
            app.command_text.push(ch);
        }
        _ => return global_chord(app, key, modifiers),
    }
    false
}

/// Run a command and turn its outcome into the event loop's quit flag.
/// `Unavailable` - nothing to undo, say - is not a quit either.
fn run_command(app: &mut App, command: Command) -> bool {
    matches!(command.run(app), Outcome::Quit)
}

/// Keys while the Save As box is open: it has them all. Returns the quit
/// flag, for the save a quit was waiting on.
fn dispatch_save_as(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    let Some(state) = &mut app.save_as else {
        return false;
    };
    let quitting = state.quitting;
    if state.replacing.is_some() {
        match key {
            KeyCode::Char('y') | KeyCode::Char('Y') => {}
            // Back to the name, which may only want a letter changed.
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                state.replacing = None;
                return false;
            }
            _ => return false,
        }
    } else {
        let chord = modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key {
            KeyCode::Enter => {}
            KeyCode::Esc => {
                app.save_as = None;
                return false;
            }
            KeyCode::Left => state.line.left(),
            KeyCode::Right => state.line.right(),
            KeyCode::Home => state.line.home(),
            KeyCode::End => state.line.end(),
            KeyCode::Backspace => state.line.backspace(),
            KeyCode::Delete => state.line.delete(),
            KeyCode::Char(ch) if !chord => state.line.insert(ch),
            _ => {}
        }
        if key != KeyCode::Enter {
            return false;
        }
    }
    if !app.save_as_enter() || !quitting {
        return false;
    }
    // The quit goes on: the next new file's name, or out.
    if app.save_all_modified() {
        return true;
    }
    if let Some(state) = &mut app.save_as {
        state.quitting = true;
    }
    false
}

/// The file-creation, replace-all and quit confirmations.
fn dispatch_confirm(app: &mut App, key: KeyCode) -> bool {
    if app.confirm_quit {
        return match key {
            // Write every unsaved buffer and leave.
            KeyCode::Char('s') | KeyCode::Char('S') => {
                app.confirm_quit = false;
                let ok = app.save_all_modified();
                if ok {
                    return true;
                }
                // A new file wants its name first; the quit waits for it.
                if let Some(state) = &mut app.save_as {
                    state.quitting = true;
                    return false;
                }
                // A failed write must not look like a successful quit.
                app.status_message = Some("quit canceled: write failed".to_string());
                false
            }
            // Leave with the edits still only in memory.
            KeyCode::Char('q') | KeyCode::Char('Q') => true,
            _ => {
                app.confirm_quit = false;
                false
            }
        };
    }
    match key {
        KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
            if app.confirm_replace {
                app.apply_replace();
            } else {
                app.confirm_create_file();
            }
        }
        KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Char('q') => {
            app.confirm_create = None;
            app.confirm_replace = false;
        }
        _ => {}
    }
    false
}

fn dispatch_replace(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let field = match &app.replace {
        Some(state) => state.field,
        None => return false,
    };
    match field {
        ReplaceField::Find | ReplaceField::Replace => match key {
            KeyCode::Tab => app.replace_cycle_field(true),
            KeyCode::BackTab => app.replace_cycle_field(false),
            KeyCode::Enter => app.replace_set_field(ReplaceField::List),
            KeyCode::Backspace => app.replace_pop_char(),
            KeyCode::Char(c) if !c.is_control() && !ctrl => app.replace_push_char(c),
            KeyCode::Esc => app.replace = None,
            _ => return global_chord(app, key, modifiers),
        },
        ReplaceField::List => match key {
            KeyCode::Tab => app.replace_cycle_field(true),
            KeyCode::BackTab => app.replace_cycle_field(false),
            KeyCode::Down => app.replace_move(1),
            KeyCode::Up => app.replace_move(-1),
            KeyCode::Char(' ') => app.replace_toggle(),
            KeyCode::Char('a') if ctrl => app.replace_toggle_all(),
            KeyCode::Enter => app.request_replace(),
            KeyCode::Esc => app.replace = None,
            _ => return global_chord(app, key, modifiers),
        },
    }
    false
}

fn dispatch_links(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let alt = modifiers.contains(KeyModifiers::ALT);
    match key {
        KeyCode::Down => app.link_move(1),
        KeyCode::Up => app.link_move(-1),
        KeyCode::Enter => app.follow_link(SplitMode::SameView),
        // The split chords, applied to the link: follow it into a new
        // window to the right or below.
        KeyCode::Char('r') if alt => app.follow_link(SplitMode::Split(Direction::SideBySide)),
        KeyCode::Char('s') if alt => app.follow_link(SplitMode::Split(Direction::Stacked)),
        KeyCode::Char('c') if ctrl => app.copy_selected_link(),
        KeyCode::Esc => app.links_open = false,
        _ => return global_chord(app, key, modifiers),
    }
    false
}

fn dispatch_picker(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    match key {
        KeyCode::Char(c) if !c.is_control() && !ctrl => {
            if let Some(picker) = &mut app.picker {
                picker.query.push(c);
            }
            app.refresh_picker();
        }
        KeyCode::Backspace => {
            if let Some(picker) = &mut app.picker {
                picker.query.pop();
            }
            app.refresh_picker();
        }
        KeyCode::Down => app.picker_move(1),
        KeyCode::Up => app.picker_move(-1),
        KeyCode::Enter => app.picker_activate(),
        KeyCode::Esc => app.picker = None,
        _ => return global_chord(app, key, modifiers),
    }
    false
}

fn dispatch_file_search(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    match key {
        KeyCode::Char(c) if !c.is_control() && !ctrl => {
            if let Some(state) = &mut app.file_search {
                state.query.push(c);
            }
            app.refresh_file_search();
        }
        KeyCode::Backspace => {
            if let Some(state) = &mut app.file_search {
                state.query.pop();
            }
            app.refresh_file_search();
        }
        KeyCode::Down => app.file_search_move(1),
        KeyCode::Up => app.file_search_move(-1),
        KeyCode::Enter => app.file_search_activate(),
        KeyCode::Esc => app.file_search = None,
        _ => return global_chord(app, key, modifiers),
    }
    false
}

fn dispatch_search(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    match key {
        KeyCode::Char(c) if !c.is_control() && !modifiers.contains(KeyModifiers::CONTROL) => {
            app.active_view_mut().search.query.push(c);
            app.refresh_search();
        }
        KeyCode::Backspace => {
            app.active_view_mut().search.query.pop();
            app.refresh_search();
        }
        KeyCode::Enter => app.next_search_match(),
        // Closing the bar keeps the query, the pattern and the matches, so
        // F3 can carry on from here; the highlight goes with the bar.
        KeyCode::Esc => app.active_view_mut().search.open = false,
        _ => return global_chord(app, key, modifiers),
    }
    false
}

/// Keys over the help overlay: scroll it, or close it. Chords still work,
/// so Ctrl-Q from the help quits.
fn dispatch_help(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    let pages = help_pages();
    let count = pages.len();
    app.help_page = app.help_page.min(count.saturating_sub(1));
    let last = app.help_last_row();
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let scroll = app.help_scroll;
    match key {
        KeyCode::Esc => app.help_open = false,
        // The key that opened it closes it, in all three spellings.
        KeyCode::Char('?' | '/' | '7') if ctrl => app.help_open = false,
        // The pages, wrapping at either end; each starts at its top.
        KeyCode::Right | KeyCode::Tab => {
            app.help_page = (app.help_page + 1) % count.max(1);
            app.help_scroll = 0;
        }
        KeyCode::Left | KeyCode::BackTab => {
            app.help_page = (app.help_page + count.max(1) - 1) % count.max(1);
            app.help_scroll = 0;
        }
        KeyCode::Down => app.help_scroll = (scroll + 1).min(last),
        KeyCode::Up => app.help_scroll = scroll.saturating_sub(1),
        KeyCode::PageDown => app.help_scroll = (scroll + 10).min(last),
        KeyCode::PageUp => app.help_scroll = scroll.saturating_sub(10),
        KeyCode::Home => app.help_scroll = 0,
        KeyCode::End => app.help_scroll = last,
        _ => return global_chord(app, key, modifiers),
    }
    false
}

fn dispatch_stats(app: &mut App, _key: KeyCode) -> bool {
    app.stats_open = false;
    false
}

/// Keys while a menu is open: `Left`/`Right` move between menus,
/// `Up`/`Down` within one, `Enter` runs the row and closes, `Esc` closes,
/// another menu's `Alt` letter switches to it. A letter does nothing.
fn dispatch_menu(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    let Some(mut menu) = app.menu else {
        return false;
    };
    let count = MENUS.len();
    let rows = MENUS[menu.index].2.len();
    let alt = modifiers.contains(KeyModifiers::ALT);
    match key {
        KeyCode::Esc => app.menu = None,
        KeyCode::Right => {
            menu.index = (menu.index + 1) % count;
            menu.selection = 0;
            app.menu = Some(menu);
        }
        KeyCode::Left => {
            menu.index = (menu.index + count - 1) % count;
            menu.selection = 0;
            app.menu = Some(menu);
        }
        KeyCode::Down => {
            menu.selection = menu_step(menu.index, menu.selection, true, true);
            app.menu = Some(menu);
        }
        KeyCode::Up => {
            menu.selection = menu_step(menu.index, menu.selection, false, true);
            app.menu = Some(menu);
        }
        KeyCode::Home => {
            menu.selection = 0;
            app.menu = Some(menu);
        }
        KeyCode::End => {
            menu.selection = rows.saturating_sub(1);
            app.menu = Some(menu);
        }
        KeyCode::Enter => {
            app.menu = None;
            if let Some(command) = menu_command(menu.index, menu.selection) {
                return run_command(app, command);
            }
        }
        KeyCode::F(10) => app.menu = None,
        KeyCode::Char(letter) if alt => {
            if let Some(index) = MENUS.iter().position(|(_, m, _)| *m == letter) {
                app.open_menu(index);
            }
        }
        _ => {}
    }
    false
}

/// Keys while the outline panel has them: the selection moves, `Enter`
/// jumps and gives the keys back to the document, `Esc` only gives them
/// back. The panel stays either way; `Ctrl-T` is what hides it.
fn dispatch_outline(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    if modifiers.contains(KeyModifiers::ALT) {
        return global_chord(app, key, modifiers);
    }
    let len = app.active_buffer().doc.headings.len();
    let last = len.saturating_sub(1);
    match key {
        KeyCode::Down => app.outline_selection = (app.outline_selection + 1).min(last),
        KeyCode::Up => app.outline_selection = app.outline_selection.saturating_sub(1),
        KeyCode::PageDown => app.outline_selection = (app.outline_selection + 10).min(last),
        KeyCode::PageUp => app.outline_selection = app.outline_selection.saturating_sub(10),
        KeyCode::Home => app.outline_selection = 0,
        KeyCode::End => app.outline_selection = last,
        KeyCode::Enter => {
            app.jump_to_heading(app.outline_selection);
            app.focus = Focus::Document;
        }
        KeyCode::Esc => app.focus = Focus::Document,
        KeyCode::Tab => app.step_window(1),
        KeyCode::BackTab => app.step_window(-1),
        _ => return global_chord(app, key, modifiers),
    }
    false
}

#[cfg(test)]
mod tests {
    use super::App;
    use super::ArgsAction;
    use super::Command;
    use super::MenuItem;
    use super::Mode;
    use super::SplitMode;
    use super::dispatch;
    use super::panel::Panel;
    use super::resolve_args;
    use super::{
        Drag, ReplaceField, Unit, dispatch_mouse, dispatch_mouse_at, drag_tick, help_pages,
    };
    use crate::core::config;
    use crate::core::config::{Config, Session, SessionView, ThemeName};
    use crate::core::edit::Cursor;
    use crate::core::line::Line;
    use crate::core::model::Role;
    use crate::ui;
    use crate::window::Direction;
    use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn version_flag_wins() {
        assert_eq!(resolve_args(&["--version".into()]), ArgsAction::Version);
        assert_eq!(resolve_args(&["-V".into()]), ArgsAction::Version);
    }

    #[test]
    fn no_file_means_the_session_or_a_new_file_never_usage() {
        assert_eq!(resolve_args(&[]), ArgsAction::Restore { theme: None });
        assert_eq!(
            resolve_args(&["--theme=light".into()]),
            ArgsAction::Restore {
                theme: Some(ThemeName::Light)
            }
        );
    }

    #[test]
    fn a_bare_flag_is_still_a_usage_error() {
        assert_eq!(resolve_args(&["--help".into()]), ArgsAction::Usage);
    }

    #[test]
    fn paths_are_an_open() {
        assert_eq!(
            resolve_args(&["notes.md".into()]),
            ArgsAction::Open {
                paths: vec!["notes.md".into()],
                theme: None,
            }
        );
        assert_eq!(
            resolve_args(&["a.md".into(), "b.md".into()]),
            ArgsAction::Open {
                paths: vec!["a.md".into(), "b.md".into()],
                theme: None,
            }
        );
    }

    #[test]
    fn the_theme_flag_selects_the_theme() {
        let open = |args: &[&str]| match resolve_args(
            &args.iter().map(|s| (*s).to_string()).collect::<Vec<_>>(),
        ) {
            ArgsAction::Open { theme, .. } => theme,
            other => panic!("expected an open, got {other:?}"),
        };
        assert_eq!(open(&["--theme=light", "a.md"]), Some(ThemeName::Light));
        assert_eq!(
            open(&["--theme", "minimal", "a.md"]),
            Some(ThemeName::Minimal)
        );
        assert_eq!(open(&["a.md", "--theme=light"]), Some(ThemeName::Light));
        // Absent means absent, so the config file still has its say.
        assert_eq!(open(&["a.md"]), None);
        // A mistyped theme is a usage error, not a silent default.
        assert_eq!(
            resolve_args(&["--theme=dark".into(), "a.md".into()]),
            ArgsAction::Usage
        );
        assert_eq!(resolve_args(&["--theme".into()]), ArgsAction::Usage);
    }

    fn temp_markdown(tag: &str, body: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("emi-test-{}-{tag}-{n}.md", std::process::id()));
        std::fs::write(&path, body).expect("write temp markdown");
        path
    }

    /// A document naming a real PNG beside it, in an app whose terminal
    /// draws pictures and has said how big a cell is.
    fn open_with_picture(tag: &str, body: &str) -> App {
        let path = temp_markdown(tag, body);
        let png = path.with_file_name(format!("{tag}-pic.png"));
        image::RgbaImage::from_pixel(400, 300, image::Rgba([1, 2, 3, 255]))
            .save(&png)
            .expect("write png");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("PIC", png.file_name().unwrap().to_str().unwrap());
        std::fs::write(&path, text).unwrap();
        let mut app = App::open_with(&path, Config::default()).expect("open app");
        app.kitty = true;
        app.update_cells((10, 20), 40);
        app
    }

    #[test]
    fn a_picture_is_placed_under_its_placeholder_and_cropped_by_the_scroll() {
        let mut app = open_with_picture(
            "pic",
            "Before

![cat](PIC)

After
",
        );
        // Outer rects: the content is 80x40 from (2, 2).
        let leaves = [(0usize, Rect::new(0, 0, 84, 42))];
        app.relayout_view(0, 80);
        let layout = &app.views[0].layout;
        assert_eq!(layout.images.len(), 1);
        assert_eq!((layout.images[0].cols, layout.images[0].rows), (40, 15));
        let first = layout.images[0].row;
        let placed = app.image_placements(&leaves);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].id, 1);
        assert_eq!((placed[0].col, placed[0].row), (2, 2 + first as u16));
        assert_eq!((placed[0].cols, placed[0].rows), (40, 15));
        assert_eq!(placed[0].crop, (0, 0, 400, 300));
        // Scrolled so the top three reserved rows are gone: the picture
        // starts at the pane's first row and shows its lower four fifths.
        app.views[0].scroll = first + 3;
        let placed = app.image_placements(&leaves);
        assert_eq!(placed[0].row, 2);
        assert_eq!(placed[0].rows, 12);
        assert_eq!(placed[0].crop, (0, 60, 400, 240));
        // A short pane cuts the bottom: five rows show, the top third.
        app.views[0].scroll = first;
        let short = [(0usize, Rect::new(0, 0, 84, 6))];
        let placed = app.image_placements(&short);
        assert_eq!(placed[0].rows, 5);
        assert_eq!(placed[0].crop, (0, 0, 400, 100));
        // A message is the status bar's and covers nothing of it.
        app.status_message = Some("hello".to_string());
        assert_eq!(app.image_placements(&short)[0].rows, 5);
        app.status_message = None;
        // An overlay over the window hides the picture.
        app.stats_open = true;
        assert!(app.image_placements(&leaves).is_empty());
        app.stats_open = false;
    }

    #[test]
    fn a_picture_stays_while_the_page_is_edited() {
        let mut app = open_with_picture("pic-edit", "Before\n\n![cat](PIC)\n\nAfter\n");
        let leaves = [(0usize, Rect::new(0, 0, 84, 42))];
        app.relayout_view(0, 80);
        let reading = app.image_placements(&leaves);
        app.set_mode(Mode::Edit);
        app.relayout_view(0, 80);
        // The page keeps its place, blank lines and all.
        assert_eq!(app.image_placements(&leaves), reading);
        // On its own line the name is as typed, and the picture is under it.
        app.active_view_mut().cursor = Cursor::new(2, 3);
        app.relayout_view(0, 80);
        assert_eq!(app.image_placements(&leaves), reading);
        // A line put in above moves it down one.
        app.active_view_mut().cursor = Cursor::new(0, 0);
        app.insert_newline();
        app.relayout_view(0, 80);
        let moved = app.image_placements(&leaves);
        assert_eq!(moved[0].row, reading[0].row + 1);
        // Its name spoiled, it is gone, and the text closes up.
        let rows = app.live().row_count();
        app.active_view_mut().cursor = Cursor::new(3, 0);
        app.delete_forward();
        app.delete_forward();
        app.relayout_view(0, 80);
        assert!(app.image_placements(&leaves).is_empty());
        assert_eq!(app.live().row_count(), rows - 15);
    }

    #[test]
    fn the_terminal_is_sent_each_picture_once_and_moves_only_when_the_screen_does() {
        let mut app = open_with_picture(
            "pic-bytes",
            "![cat](PIC)
",
        );
        let leaves = [(0usize, Rect::new(0, 1, 80, 40))];
        app.relayout_view(0, 80);
        let first = app.image_bytes(&leaves);
        let text = String::from_utf8_lossy(&first);
        assert!(
            text.starts_with("\x1b_Ga=t,f=100,s=400,v=300,i=1,q=2,m=1;"),
            "{}",
            &text[..48]
        );
        assert!(text.contains("\x1b_Ga=d,q=2\x1b\\"));
        assert!(text.contains("\x1b_Ga=p,i=1,c=40,r=15,"));
        // The same frame again: nothing.
        assert!(app.image_bytes(&leaves).is_empty());
        // A scroll: a re-place and no second transmit.
        app.views[0].scroll = 2;
        let moved = String::from_utf8_lossy(&app.image_bytes(&leaves)).into_owned();
        assert!(!moved.contains("a=t,"));
        assert!(
            moved.contains("\x1b_Ga=p,i=1,c=40,r=14,x=0,y=20,w=400,h=280,"),
            "{moved}"
        );
    }

    #[test]
    fn a_picture_that_cannot_be_read_is_a_placeholder_and_m_says_why() {
        let mut app = open_with_picture(
            "pic-missing",
            "![cat](PIC)

![gone](nope.png)
",
        );
        app.relayout_view(0, 80);
        assert_eq!(app.views[0].layout.images.len(), 1);
        app.reveal_image();
        app.reveal_image();
        let said = app.status_message.clone().unwrap_or_default();
        assert!(
            said.starts_with("gone -> nope.png (2/2); cannot read"),
            "{said}"
        );
    }

    /// An app with no menu bar, so the screen is laid out as the tests
    /// written before milestone 13 expect: the tabs on row 0, the windows
    /// from row 1. A test of the bar sets `config.menu` back.
    fn open_one(tag: &str, body: &str) -> (App, PathBuf) {
        let path = temp_markdown(tag, body);
        let mut app = App::open(&path).expect("open app");
        app.config.menu = false;
        (app, path)
    }

    /// Two windows side by side with the border between them, as the event
    /// loop would hand them over.
    fn two_panes() -> (Vec<(usize, Rect)>, Vec<Rect>) {
        (
            vec![(0, Rect::new(0, 1, 40, 9)), (1, Rect::new(41, 1, 39, 9))],
            vec![Rect::new(40, 1, 1, 9)],
        )
    }

    /// The geometry a mouse event is routed against.
    fn frame<'a>(leaves: &'a [(usize, Rect)], borders: &'a [Rect], width: u16) -> super::Frame<'a> {
        super::Frame {
            width,
            tree: Rect::new(0, 1, width, 9),
            leaves,
            borders,
            files: None,
            headings: None,
            file_menu: None,
            menu: None,
            overlay: None,
        }
    }

    fn mouse_at(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn the_wheel_scrolls_the_window_under_the_pointer() {
        // Not the focused one. A terminal, a browser and an editor all scroll
        // what the pointer is over, and taking the focus with the wheel would
        // move the cursor somewhere the user did not click.
        let long = "A paragraph.\n\n".repeat(60);
        let (mut app, path) = open_one("wheel", &long);
        app.split(SplitMode::Split(Direction::SideBySide));
        app.active = 0;
        let (panes, borders) = two_panes();
        let only = frame(&panes, &borders, 80);

        dispatch_mouse(&mut app, mouse_at(MouseEventKind::ScrollDown, 50, 4), &only);
        assert_eq!(app.views[1].scroll, super::WHEEL_STEP);
        assert_eq!(app.views[0].scroll, 0, "the other window stayed put");
        assert_eq!(app.active, 0, "and the focus did not move");

        dispatch_mouse(&mut app, mouse_at(MouseEventKind::ScrollUp, 50, 4), &only);
        assert_eq!(app.views[1].scroll, 0);
        // Scrolling up at the top stays at the top rather than wrapping.
        dispatch_mouse(&mut app, mouse_at(MouseEventKind::ScrollUp, 50, 4), &only);
        assert_eq!(app.views[1].scroll, 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_click_in_a_window_focuses_it() {
        let (mut app, path) = open_one("focus", "# One\n\ntext\n");
        app.split(SplitMode::Split(Direction::SideBySide));
        app.active = 0;
        let (panes, borders) = two_panes();
        let frame = frame(&panes, &borders, 80);
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 50, 4),
            &frame,
        );
        assert_eq!(app.active, 1);
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 5, 4),
            &frame,
        );
        assert_eq!(app.active, 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_click_on_the_tab_bar_selects_that_tab() {
        let (mut app, path) = open_one("tabclick", "# One\n");
        let other = temp_markdown("tabclick-b", "# Two\n");
        app.open_path(&other, 80).expect("open");
        app.select_view(0);
        // Row zero is the tab bar, whatever the windows below it are.
        let names = app.tab_names();
        let second = names[0].chars().count() + 3 + 2;
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), second as u16, 0),
            &frame(&one_pane().0, &[], 80),
        );
        assert_eq!(app.active, 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_click_on_a_checkbox_ticks_that_one() {
        // `Space` ticks the first box in view because the reader has no
        // cursor to mean "this one". A click does mean this one.
        let source = "- [ ] first\n- [ ] second\n";
        let (mut app, path) = open_one("clickbox", source);
        let pane = vec![(0, Rect::new(0, 0, 42, 11))];
        let only = frame(&pane, &[], 40);
        // The text starts at column 2, row 2, and the list sits two columns
        // in, so the second item's box is at column 4, row 3.
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 4, 3),
            &only,
        );
        let text = &app.buffers[0].text;
        assert!(
            text.starts_with("- [ ] first"),
            "the first box is untouched"
        );
        assert!(text.contains("- [x] second"), "got {text:?}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_click_on_a_link_follows_it() {
        let dir = std::env::temp_dir().join(format!("emi-clicklink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("other.md"), "# Other\n").expect("target");
        let host = dir.join("host.md");
        std::fs::write(&host, "See [other](other.md) here.\n").expect("host");

        let mut app = App::open(&host).expect("open app");
        app.config.menu = false;
        let pane = vec![(0, Rect::new(0, 0, 42, 11))];
        let only = frame(&pane, &[], 40);
        // `See ` is four columns, so the link starts four into the text.
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 7, 2),
            &only,
        );
        assert_eq!(app.buffers.len(), 2, "the target opened");
        assert!(
            app.active_buffer().path.ends_with("other.md"),
            "got {:?}",
            app.active_buffer().path
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_click_in_the_editor_puts_the_cursor_where_it_landed() {
        // The inverse of the arithmetic the caret is painted with, so a
        // click inside a tab or on either half of a wide character lands on
        // that character.
        let source = "first line\n\tindented\n\u{4f60}\u{597d} wide\n";
        let (mut app, path) = open_one("clickedit", source);
        app.set_mode(Mode::Edit);
        let pane = vec![(0, Rect::new(0, 0, 42, 11))];
        let only = frame(&pane, &[], 40);
        let click = |app: &mut App, column: u16, row: u16| {
            dispatch_mouse(
                app,
                mouse_at(MouseEventKind::Down(MouseButton::Left), sc(column), sr(row)),
                &only,
            );
        };

        click(&mut app, 6, 1);
        assert_eq!(app.active_view().cursor, Cursor::new(0, 6));
        // The line renders without its tab, so what is under the pointer is
        // the `d` of the text.
        click(&mut app, 2, 2);
        assert_eq!(app.active_view().cursor, Cursor::new(1, 3));
        // With the cursor on it the tab is there: one character wide to the
        // buffer and four columns wide on screen.
        click(&mut app, 1, 2);
        assert_eq!(app.active_view().cursor, Cursor::new(1, 0));
        click(&mut app, 4, 2);
        assert_eq!(app.active_view().cursor, Cursor::new(1, 1));
        // The right half of the second wide character.
        click(&mut app, 3, 3);
        assert_eq!(app.active_view().cursor, Cursor::new(2, 1));
        // Past the end of a line stops at its end.
        click(&mut app, 38, 1);
        assert_eq!(app.active_view().cursor.line, 0);
        assert!(app.active_view().cursor.col <= 10);
        // The margin is the start of its line's text.
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 0, sr(2)),
            &only,
        );
        assert_eq!(app.active_view().cursor, Cursor::new(1, 1));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_double_click_on_rendered_text_takes_the_word_that_was_under_it() {
        let (mut app, path) = open_one("clickmarks", "one\n\n- some **bold** text\n");
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        app.live();
        let row = &app.active_view().pane_rows(2, 1)[0];
        let shown: String = row.spans.iter().map(|span| span.text.as_str()).collect();
        let column = shown[..shown.find("bold").expect("shown")].chars().count() as u16;
        let now = std::time::Instant::now();
        let down = mouse_at(MouseEventKind::Down(MouseButton::Left), sc(column), sr(3));
        dispatch_mouse_at(&mut app, down, &only, now);
        assert_eq!(app.active_view().cursor, Cursor::new(2, 9));
        // The marks are there now and the text has moved, but a drag that
        // has not left the cell selects none of it.
        drag(&mut app, &only, column, 3);
        assert_eq!(app.active_view().anchor, None);
        dispatch_mouse_at(&mut app, down, &only, now);
        assert_eq!(selected(&app).as_deref(), Some("bold"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_click_on_prose_or_a_title_only_moves_the_focus() {
        // Nothing to do, and inventing something - a jump, a selection, a
        // cursor the reader does not have - would be a surprise.
        let source = "Just a paragraph of prose.\n";
        let (mut app, path) = open_one("clickprose", source);
        let before = app.buffers[0].text.clone();
        let pane = vec![(0, Rect::new(0, 0, 42, 11))];
        let only = frame(&pane, &[], 40);
        for (column, row) in [(7u16, 2u16), (7, 0)] {
            dispatch_mouse(
                &mut app,
                mouse_at(MouseEventKind::Down(MouseButton::Left), column, row),
                &only,
            );
        }
        assert_eq!(app.buffers.len(), 1);
        assert_eq!(app.buffers[0].text, before);
        assert_eq!(app.active, 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn dragging_a_border_moves_it_to_the_pointer() {
        let (mut app, path) = open_one("dragborder", "# One\n\ntext\n");
        app.split(SplitMode::Split(Direction::SideBySide));
        let (panes, borders) = two_panes();
        let only = frame(&panes, &borders, 80);

        // Press on the border column, then move the pointer: the border
        // follows, and the ratio is taken from where the pointer is rather
        // than stepped like the resize keys.
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 40, 4),
            &only,
        );
        assert_eq!(app.drag, Some(Drag::Border(0)));
        let before = app.tree.rects(only.tree)[0].1.width;
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Drag(MouseButton::Left), 20, 4),
            &only,
        );
        let after = app.tree.rects(only.tree)[0].1.width;
        assert!(after < before, "{after} should be narrower than {before}");

        // Releasing lets go, so a later move is not still dragging.
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Up(MouseButton::Left), 20, 4),
            &only,
        );
        assert_eq!(app.drag, None);
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Drag(MouseButton::Left), 60, 4),
            &only,
        );
        assert_eq!(app.tree.rects(only.tree)[0].1.width, after);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_drag_cannot_squeeze_a_pane_to_nothing() {
        // The same clamp the resize keys use, so a drag off the left edge
        // leaves a pane to read rather than a sliver.
        let (mut app, path) = open_one("dragclamp", "# One\n");
        app.split(SplitMode::Split(Direction::SideBySide));
        let (panes, borders) = two_panes();
        let only = frame(&panes, &borders, 80);
        app.drag = Some(Drag::Border(0));
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Drag(MouseButton::Left), 0, 4),
            &only,
        );
        let width = app.tree.rects(only.tree)[0].1.width;
        assert!(
            width >= 80 / 5 - 1,
            "a fifth of the width at least, less the divider, got {width}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_press_on_a_border_does_not_move_the_focus() {
        // A border belongs to no window, so there is nothing to focus and
        // nothing in a document to click.
        let (mut app, path) = open_one("borderfocus", "# One\n");
        app.split(SplitMode::Split(Direction::SideBySide));
        app.active = 1;
        let (panes, borders) = two_panes();
        let only = frame(&panes, &borders, 80);
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 40, 4),
            &only,
        );
        assert_eq!(app.active, 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_overlay_swallows_the_mouse() {
        // The document underneath is not what the keys are talking to
        // either, and a click that moved the focus behind an overlay would
        // be a change with nothing on screen to show it.
        let long = "A paragraph.\n\n".repeat(60);
        let (mut app, path) = open_one("overlaymouse", &long);
        app.split(SplitMode::Split(Direction::SideBySide));
        app.active = 0;
        app.stats_open = true;
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::ScrollDown, 50, 4),
            &frame(&two_panes().0, &[], 80),
        );
        assert_eq!(app.views[1].scroll, 0);
        assert_eq!(app.active, 0);
        let _ = std::fs::remove_file(&path);
    }

    // -- milestone 10: the mouse selects text ---------------------------------

    /// A pane with forty columns by eight rows of content. The tests below
    /// speak in columns of the text from 0 and rows of it from 1, and the
    /// press, drag and release helpers turn those into the screen's.
    fn editor_pane() -> Vec<(usize, Rect)> {
        vec![(0, Rect::new(0, 0, 44, 10))]
    }

    /// Screen column for a content column.
    fn sc(column: u16) -> u16 {
        column + 2
    }

    /// Screen row for a content row, counted from 1.
    fn sr(row: u16) -> u16 {
        row + 1
    }

    /// A press that is never a double-click: each one is dated ten seconds
    /// after the last, since two real presses in one test land well inside
    /// the double-click interval.
    fn press(app: &mut App, frame: &super::Frame, column: u16, row: u16) {
        press_at(app, frame, sc(column), sr(row));
    }

    /// The same, at a column and a row of the screen.
    fn press_at(app: &mut App, frame: &super::Frame, column: u16, row: u16) {
        static PRESSES: AtomicUsize = AtomicUsize::new(0);
        let spaced = std::time::Instant::now()
            + std::time::Duration::from_secs(10 * PRESSES.fetch_add(1, Ordering::SeqCst) as u64);
        dispatch_mouse_at(
            app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), column, row),
            frame,
            spaced,
        );
    }

    fn drag(app: &mut App, frame: &super::Frame, column: u16, row: u16) {
        dispatch_mouse(
            app,
            mouse_at(MouseEventKind::Drag(MouseButton::Left), sc(column), sr(row)),
            frame,
        );
    }

    fn release(app: &mut App, frame: &super::Frame, column: u16, row: u16) {
        dispatch_mouse(
            app,
            mouse_at(MouseEventKind::Up(MouseButton::Left), sc(column), sr(row)),
            frame,
        );
    }

    fn selected(app: &App) -> Option<String> {
        app.selection_range()
            .filter(|range| !range.is_empty())
            .map(|range| app.active_buffer().text[range.from..range.to].to_string())
    }

    #[test]
    fn a_drag_in_the_editor_selects_from_the_press_to_the_pointer() {
        let (mut app, path) = open_one("dragselect", "first line\nsecond line\nthird\n");
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        press(&mut app, &only, 2, 1);
        assert_eq!(app.active_view().cursor, Cursor::new(0, 2));
        assert_eq!(
            app.drag,
            Some(Drag::Text {
                view: 0,
                origin: Cursor::new(0, 2),
                unit: Unit::Char,
                pointer: None,
            })
        );
        drag(&mut app, &only, 4, 2);
        assert_eq!(app.active_view().anchor, Some(Cursor::new(0, 2)));
        assert_eq!(app.active_view().cursor, Cursor::new(1, 4));
        assert_eq!(selected(&app).as_deref(), Some("rst line\nseco"));
        assert_eq!(app.edit_status().mode, "SELECT");
        // Dragging back above the press turns the selection around.
        drag(&mut app, &only, 0, 1);
        assert_eq!(selected(&app).as_deref(), Some("fi"));
        // Releasing ends the drag and leaves the selection standing for the
        // next key, and a later drag with nothing held moves nothing.
        release(&mut app, &only, 0, 1);
        assert_eq!(app.drag, None);
        assert_eq!(selected(&app).as_deref(), Some("fi"));
        drag(&mut app, &only, 8, 2);
        assert_eq!(selected(&app).as_deref(), Some("fi"));
        // Typing replaces it, as it does a selection drawn with Shift.
        dispatch(&mut app, KeyCode::Char('X'), KeyModifiers::SHIFT, 8);
        assert!(app.active_buffer().text.starts_with("Xrst line\n"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_press_that_never_moves_selects_nothing() {
        // The anchor is set when the pointer leaves the press cell and
        // dropped if it comes back, so a click is a click and the status
        // line never says SELECT over an empty span.
        let (mut app, path) = open_one("dragstill", "first line\nsecond line\n");
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        press(&mut app, &only, 3, 1);
        release(&mut app, &only, 3, 1);
        assert_eq!(app.active_view().anchor, None);
        assert_eq!(app.edit_status().mode, "EDIT");
        press(&mut app, &only, 3, 1);
        drag(&mut app, &only, 3, 1);
        assert_eq!(app.active_view().anchor, None);
        drag(&mut app, &only, 6, 1);
        assert_eq!(selected(&app).as_deref(), Some("st "));
        drag(&mut app, &only, 3, 1);
        assert_eq!(app.active_view().anchor, None);
        assert_eq!(app.edit_status().mode, "EDIT");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_plain_click_drops_a_selection_and_a_shift_click_extends_it() {
        // Found while planning milestone 10: the click went through
        // `set_cursor`, which leaves the anchor alone, so a click with a
        // selection standing extended it rather than dropping it.
        let (mut app, path) = open_one("clickdrop", "first line\nsecond line\n");
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        for _ in 0..3 {
            dispatch(&mut app, KeyCode::Right, KeyModifiers::SHIFT, 8);
        }
        assert_eq!(selected(&app).as_deref(), Some("fir"));
        press(&mut app, &only, 7, 1);
        assert_eq!(app.active_view().anchor, None);
        assert_eq!(app.active_view().cursor, Cursor::new(0, 7));
        // The goal column follows the click, so Down aims at column 7 and
        // not at wherever the cursor had been furthest.
        assert_eq!(app.active_view().goal_col, None);

        let shifted = |column, row| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: sc(column),
            row: sr(row),
            modifiers: KeyModifiers::SHIFT,
        };
        dispatch_mouse(&mut app, shifted(3, 2), &only);
        assert_eq!(app.active_view().anchor, Some(Cursor::new(0, 7)));
        assert_eq!(selected(&app).as_deref(), Some("ine\nsec"));
        // A second shifted click keeps the anchor and moves the far end.
        dispatch_mouse(&mut app, shifted(1, 1), &only);
        assert_eq!(app.active_view().anchor, Some(Cursor::new(0, 7)));
        assert_eq!(selected(&app).as_deref(), Some("irst l"));
        // And a drag from a shifted press extends from that anchor, not
        // from the press.
        drag(&mut app, &only, 9, 1);
        assert_eq!(selected(&app).as_deref(), Some("in"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_double_click_selects_the_word_and_a_triple_click_the_line() {
        let (mut app, path) = open_one("dblclick", "first line\nsecond.word here\nlast\n");
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        let t0 = std::time::Instant::now();
        let at = |app: &mut App, column, row, ms| {
            dispatch_mouse_at(
                app,
                mouse_at(MouseEventKind::Down(MouseButton::Left), sc(column), sr(row)),
                &only,
                t0 + std::time::Duration::from_millis(ms),
            );
        };
        at(&mut app, 3, 2, 0);
        assert_eq!(app.active_view().anchor, None);
        at(&mut app, 3, 2, 150);
        assert_eq!(selected(&app).as_deref(), Some("second"));
        assert_eq!(app.active_view().cursor, Cursor::new(1, 6));
        at(&mut app, 3, 2, 300);
        assert_eq!(selected(&app).as_deref(), Some("second.word here\n"));
        assert_eq!(app.active_view().cursor, Cursor::new(2, 0));
        // A fourth press starts over as a plain click.
        at(&mut app, 3, 2, 450);
        assert_eq!(app.active_view().anchor, None);
        assert_eq!(app.active_view().cursor, Cursor::new(1, 3));
        // A slow second press is a first press.
        at(&mut app, 3, 2, 2000);
        assert_eq!(app.active_view().anchor, None);
        // And so is a quick one somewhere else.
        at(&mut app, 8, 2, 2100);
        assert_eq!(app.active_view().anchor, None);
        at(&mut app, 8, 2, 2200);
        // Column 8 is inside `word`; the punctuation is its own run.
        assert_eq!(selected(&app).as_deref(), Some("word"));
        at(&mut app, 6, 2, 3000);
        at(&mut app, 6, 2, 3100);
        assert_eq!(selected(&app).as_deref(), Some("."));
        // A drag after a double-click grows by words, from the run's start
        // to the end of the word under the pointer.
        drag(&mut app, &only, 13, 2);
        assert_eq!(selected(&app).as_deref(), Some(".word here"));
        // Cutting a triple-click takes the line out whole.
        at(&mut app, 0, 3, 5000);
        at(&mut app, 0, 3, 5100);
        at(&mut app, 0, 3, 5200);
        assert_eq!(selected(&app).as_deref(), Some("last\n"));
        dispatch(&mut app, KeyCode::Char('x'), KeyModifiers::CONTROL, 8);
        assert_eq!(app.active_buffer().text, "first line\nsecond.word here\n");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_drag_past_the_edge_of_the_pane_scrolls_it() {
        // The pointer below the pane means the row below the last one
        // shown, and `ensure_cursor_visible` turns that into a scroll; above
        // it, the row above the first. A terminal reports a drag only while
        // the pointer moves, so each report is one row.
        let lines: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        let (mut app, path) = open_one("dragscroll", &lines);
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        press(&mut app, &only, 0, 1);
        // Row 12 is past the pane altogether.
        drag(&mut app, &only, 0, 12);
        assert_eq!(app.active_view().cursor, Cursor::new(8, 0));
        assert_eq!(app.active_view().scroll, 1);
        drag(&mut app, &only, 3, 12);
        assert_eq!(app.active_view().cursor, Cursor::new(9, 3));
        assert_eq!(app.active_view().scroll, 2);
        // Nine whole lines of seven bytes and `lin` of the tenth.
        assert_eq!(selected(&app).as_deref().map(str::len), Some(66));
        drag(&mut app, &only, 0, 0);
        assert_eq!(app.active_view().cursor, Cursor::new(1, 0));
        assert_eq!(app.active_view().scroll, 1);
        // Off the bottom of the text it stops at the last line.
        app.active_view_mut().scroll = 25;
        drag(&mut app, &only, 0, 20);
        assert_eq!(app.active_view().cursor.line, 30);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_drag_in_the_reader_does_nothing() {
        // The reader has no cursor to drag and nothing to select; the text
        // is the editor's.
        let (mut app, path) = open_one("dragreader", "Just a paragraph of prose.\n");
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        press(&mut app, &only, 2, 1);
        assert_eq!(app.drag, None);
        drag(&mut app, &only, 10, 1);
        assert_eq!(app.active_view().anchor, None);
        assert_eq!(app.active_view().cursor, Cursor::new(0, 0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_text_drag_ends_when_the_window_is_no_longer_what_it_held() {
        // An overlay opening, the focus moving or the editor closing between
        // the press and the next report: the drag was over the window it
        // focused and goes with it rather than selecting in another.
        let (mut app, path) = open_one("dragends", "first line\nsecond line\n");
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        press(&mut app, &only, 2, 1);
        app.stats_open = true;
        drag(&mut app, &only, 6, 1);
        assert_eq!(app.drag, None);
        assert_eq!(app.active_view().anchor, None);
        app.stats_open = false;

        press(&mut app, &only, 2, 1);
        app.set_mode(Mode::Reading);
        drag(&mut app, &only, 6, 1);
        assert_eq!(app.drag, None);
        assert_eq!(app.active_view().anchor, None);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn exporting_html_writes_beside_the_document() {
        let (mut app, path) = open_one("export", "# A Title\n\nA paragraph.\n");
        assert_eq!(
            Command::ExportHtml.run(&mut app),
            crate::command::Outcome::Done
        );
        let html_path = path.with_extension("html");
        let html = std::fs::read_to_string(&html_path).expect("exported file");
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<h1>A Title</h1>"), "got {html}");
        // The heading names the page, because a browser tab and a PDF's
        // properties both show it.
        assert!(html.contains("<title>A Title</title>"), "got {html}");
        // The status line says what was written, by name.
        let said = app.status_message.clone().unwrap_or_default();
        assert!(said.starts_with("wrote "), "got {said}");
        assert!(said.ends_with(".html"), "got {said}");
        let _ = std::fs::remove_file(&html_path);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_document_with_no_heading_is_named_after_its_file() {
        let (app, path) = open_one("untitled", "Just a paragraph.\n");
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        assert_eq!(app.document_title(), stem);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn exporting_a_pdf_with_no_converter_keeps_the_html_it_made() {
        // The HTML is scaffolding when the conversion works and the whole of
        // the work when it does not. `pdf_command` points at a program that
        // cannot exist, which is the same dead end as an empty PATH.
        let mut config = Config::default();
        config.export = Some(config::Export {
            pdf_command: Some("emi-no-such-converter {html} {pdf}".to_string()),
        });
        let path = temp_markdown("pdf", "# Paper\n\nBody.\n");
        let mut app = App::open_with(&path, config).expect("open app");
        assert!(!app.export_pdf(), "there was no converter to make one");
        let said = app.status_message.clone().unwrap_or_default();
        assert!(said.contains("not found on PATH"), "got {said}");
        assert!(said.contains("kept "), "got {said}");
        let kept = path.with_extension("html");
        assert!(kept.exists(), "the HTML is still there");
        // And its temporary file is gone. The name holds the document's:
        // other tests, and other copies of emi, have theirs in there too.
        let ours = format!("emi-export-{}-", path.file_stem().unwrap().display());
        let leftovers = std::fs::read_dir(std::env::temp_dir())
            .expect("temp dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(&ours))
            .count();
        assert_eq!(leftovers, 0, "a temporary file was left behind");
        let _ = std::fs::remove_file(&kept);
        let _ = std::fs::remove_file(&path);
    }

    /// Type a run of plain characters, as a user would.
    fn keys(app: &mut App, keys: &str) {
        for ch in keys.chars() {
            dispatch(app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
    }

    /// One key with modifiers.
    fn key(app: &mut App, code: KeyCode, modifiers: KeyModifiers) -> bool {
        dispatch(app, code, modifiers, 20)
    }

    fn ctrl(app: &mut App, ch: char) -> bool {
        key(app, KeyCode::Char(ch), KeyModifiers::CONTROL)
    }

    fn alt(app: &mut App, code: KeyCode) -> bool {
        key(app, code, KeyModifiers::ALT)
    }

    fn shift(app: &mut App, code: KeyCode) -> bool {
        key(app, code, KeyModifiers::SHIFT)
    }

    fn plain(app: &mut App, code: KeyCode) -> bool {
        key(app, code, KeyModifiers::NONE)
    }

    /// Open a file and drop into the editor at its first line.
    fn open_editing(tag: &str, body: &str) -> App {
        let mut app = open_app(tag, body);
        app.set_mode(Mode::Edit);
        app
    }

    fn open_app(tag: &str, body: &str) -> App {
        let path = temp_markdown(tag, body);
        let mut app = App::open_with(&path, Config::default()).expect("open app");
        app.config.menu = false;
        app
    }

    /// One undo step per edit, and every typed character is an edit.
    fn undo_times(app: &mut App, times: usize) {
        for _ in 0..times {
            ctrl(app, 'z');
        }
    }

    fn redo_times(app: &mut App, times: usize) {
        for _ in 0..times {
            ctrl(app, 'y');
        }
    }

    // -- milestone 9: one keymap ---------------------------------------------

    #[test]
    fn enter_f2_and_ctrl_e_open_the_editor_and_esc_f2_and_ctrl_e_leave_it() {
        let mut app = open_app("m9-enter", "# Title\n\nBody.\n");
        plain(&mut app, KeyCode::Enter);
        assert_eq!(app.active_view().mode, Mode::Edit);
        plain(&mut app, KeyCode::Esc);
        assert_eq!(app.active_view().mode, Mode::Reading);
        plain(&mut app, KeyCode::F(2));
        assert_eq!(app.active_view().mode, Mode::Edit);
        plain(&mut app, KeyCode::F(2));
        assert_eq!(app.active_view().mode, Mode::Reading);
        ctrl(&mut app, 'e');
        assert_eq!(app.active_view().mode, Mode::Edit);
        ctrl(&mut app, 'e');
        assert_eq!(app.active_view().mode, Mode::Reading);
    }

    #[test]
    fn the_reader_answers_to_no_letter_and_esc_does_not_quit() {
        let text: String = (1..=60).map(|n| format!("line {n}\n\n")).collect();
        let mut app = open_app("m9-letters", &text);
        for ch in "jkhlqozfoSDLFMRiaIAvV/[]".chars() {
            let quit = keys_quit(&mut app, ch);
            assert!(!quit, "{ch:?} must not quit");
            assert_eq!(app.active_view().scroll, 0, "{ch:?} must not scroll");
            assert_eq!(
                app.active_view().mode,
                Mode::Reading,
                "{ch:?} must not edit"
            );
            assert!(!app.is_focused(Panel::Headings) && !app.links_open && !app.stats_open);
            assert!(app.command.is_none() && !app.active_view().search.open);
        }
        assert!(!plain(&mut app, KeyCode::Esc));
        assert!(!app.confirm_quit);
        // The cursor keys do what the letters used to.
        plain(&mut app, KeyCode::Down);
        assert_eq!(app.active_view().scroll, 1);
        plain(&mut app, KeyCode::End);
        assert!(app.active_view().scroll > 1);
        plain(&mut app, KeyCode::Home);
        assert_eq!(app.active_view().scroll, 0);
        plain(&mut app, KeyCode::PageDown);
        assert_eq!(app.active_view().scroll, 20);
    }

    fn keys_quit(app: &mut App, ch: char) -> bool {
        plain(app, KeyCode::Char(ch))
    }

    #[test]
    fn the_chords_open_the_overlays_from_the_reader_and_the_editor() {
        for editing in [false, true] {
            let mut app = open_app("m9-chords", "# Title\n\n[a](b.md)\n");
            (app.screen_width, app.screen_height) = (120, 24);
            if editing {
                app.set_mode(Mode::Edit);
            }
            // The outline is open from the start; Ctrl-T hides and shows
            // it, and Shift-Tab is what puts the keys in it.
            assert!(app.outline_open && !app.is_focused(Panel::Headings));
            ctrl(&mut app, 't');
            assert!(!app.outline_open);
            ctrl(&mut app, 't');
            assert!(app.outline_open);
            plain(&mut app, KeyCode::BackTab);
            assert!(app.is_focused(Panel::Headings));
            plain(&mut app, KeyCode::Esc);
            assert!(app.outline_open && !app.is_focused(Panel::Headings));
            ctrl(&mut app, 'l');
            assert!(app.links_open);
            plain(&mut app, KeyCode::Esc);
            ctrl(&mut app, 'o');
            assert!(app.picker.is_some());
            plain(&mut app, KeyCode::Esc);
            // Files is hidden at first; shown, it has the keys.
            assert!(!app.files_open);
            alt(&mut app, KeyCode::Char('b'));
            assert!(app.files_open && app.is_focused(Panel::Files));
            plain(&mut app, KeyCode::Esc);
            assert!(app.files_open && !app.is_focused(Panel::Files));
            alt(&mut app, KeyCode::Char('b'));
            assert!(!app.files_open && !app.is_focused(Panel::Files));
            ctrl(&mut app, 'g');
            assert!(app.file_search.is_some());
            plain(&mut app, KeyCode::Esc);
            ctrl(&mut app, 'r');
            assert!(app.replace.is_some());
            plain(&mut app, KeyCode::Esc);
            // Ctrl-P means nothing since the palette went in milestone 12.
            ctrl(&mut app, 'p');
            assert!(!app.overlay_open());
            plain(&mut app, KeyCode::F(1));
            assert!(app.help_open);
            plain(&mut app, KeyCode::Esc);
            // Still where it started.
            assert_eq!(app.active_view().mode.is_edit(), editing);
            assert_eq!(app.active_buffer().text, "# Title\n\n[a](b.md)\n");
        }
    }

    #[test]
    fn shift_with_a_cursor_key_selects_and_typing_replaces_the_selection() {
        let mut app = open_editing("m9-select", "alpha beta\ngamma\n");
        shift(&mut app, KeyCode::Right);
        shift(&mut app, KeyCode::Right);
        assert_eq!(
            app.selection_cursors_for(0),
            Some((Cursor::new(0, 0), Cursor::new(0, 1)))
        );
        // A movement without Shift drops the selection.
        plain(&mut app, KeyCode::Left);
        assert!(app.selection_cursors_for(0).is_none());
        // Shift-End takes the rest of the line; typing replaces it.
        shift(&mut app, KeyCode::End);
        keys(&mut app, "X");
        assert_eq!(app.active_buffer().text, "aX\ngamma\n");
        // Shift-Down spans lines; Delete takes the span.
        plain(&mut app, KeyCode::Home);
        shift(&mut app, KeyCode::Down);
        plain(&mut app, KeyCode::Delete);
        assert_eq!(app.active_buffer().text, "gamma\n");
        // Backspace does too, and a selection with nothing in it is none.
        shift(&mut app, KeyCode::Right);
        plain(&mut app, KeyCode::Backspace);
        assert_eq!(app.active_buffer().text, "amma\n");
        // Replacing a selection is one undo step.
        ctrl(&mut app, 'z');
        assert_eq!(app.active_buffer().text, "gamma\n");
    }

    #[test]
    fn ctrl_a_c_x_v_and_k_are_select_all_copy_cut_paste_and_delete_line() {
        let mut app = open_editing("m9-cut", "one\ntwo\nthree\n");
        // Ctrl-C with nothing selected copies the line; Ctrl-V pastes it.
        ctrl(&mut app, 'c');
        assert_eq!(app.clipboard_text(), Some("one\n"));
        plain(&mut app, KeyCode::Down);
        plain(&mut app, KeyCode::Home);
        ctrl(&mut app, 'v');
        assert_eq!(app.active_buffer().text, "one\none\ntwo\nthree\n");
        // The cursor sits after what was pasted; Ctrl-K deletes the line
        // under it, so step back onto the pasted one first.
        plain(&mut app, KeyCode::Up);
        ctrl(&mut app, 'k');
        assert_eq!(app.active_buffer().text, "one\ntwo\nthree\n");
        // Ctrl-X with a selection cuts it.
        shift(&mut app, KeyCode::Right);
        shift(&mut app, KeyCode::Right);
        ctrl(&mut app, 'x');
        assert_eq!(app.clipboard_text(), Some("tw"));
        assert_eq!(app.active_buffer().text, "one\no\nthree\n");
        // Ctrl-X with nothing selected cuts the line.
        ctrl(&mut app, 'x');
        assert_eq!(app.clipboard_text(), Some("o\n"));
        assert_eq!(app.active_buffer().text, "one\nthree\n");
        // Ctrl-A selects everything; Delete empties the file.
        ctrl(&mut app, 'a');
        plain(&mut app, KeyCode::Delete);
        assert_eq!(app.active_buffer().text, "");
        // Ctrl-Z / Ctrl-Y walk it back and forward.
        ctrl(&mut app, 'z');
        assert_eq!(app.active_buffer().text, "one\nthree\n");
        ctrl(&mut app, 'y');
        assert_eq!(app.active_buffer().text, "");
    }

    #[test]
    fn ctrl_shift_arrows_select_by_word_and_ctrl_home_end_go_by_document() {
        let mut app = open_editing("m9-words", "alpha beta gamma\nlast line\n");
        // Without Shift they leave the cursor alone.
        key(&mut app, KeyCode::Right, KeyModifiers::CONTROL);
        key(&mut app, KeyCode::Down, KeyModifiers::CONTROL);
        assert_eq!(app.active_view().cursor, Cursor::new(0, 0));
        let both = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
        key(&mut app, KeyCode::Right, both);
        key(&mut app, KeyCode::Right, both);
        assert_eq!(app.active_view().cursor, Cursor::new(0, 11));
        key(&mut app, KeyCode::Left, both);
        assert_eq!(app.active_view().cursor, Cursor::new(0, 6));
        key(&mut app, KeyCode::End, KeyModifiers::CONTROL);
        assert_eq!(
            app.active_view().cursor.line,
            2,
            "the line after the last newline"
        );
        key(&mut app, KeyCode::Home, KeyModifiers::CONTROL);
        assert_eq!(app.active_view().cursor, Cursor::new(0, 0));
        // Shift with a word motion selects the word.
        key(
            &mut app,
            KeyCode::Right,
            KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        );
        ctrl(&mut app, 'c');
        assert_eq!(app.clipboard_text(), Some("alpha "));
        // Page keys move by the pane's height.
        plain(&mut app, KeyCode::PageDown);
        assert_eq!(app.active_view().cursor.line, 2);
        plain(&mut app, KeyCode::PageUp);
        assert_eq!(app.active_view().cursor.line, 0);
    }

    #[test]
    fn ctrl_f_in_the_editor_moves_the_cursor_and_f3_carries_on() {
        let mut app = open_editing("m9-find", "one fox\ntwo\nthe fox again\n");
        ctrl(&mut app, 'f');
        assert!(app.active_view().search.open);
        keys(&mut app, "fox");
        plain(&mut app, KeyCode::Enter);
        // Enter is "next", from the first match to the second.
        assert_eq!(app.active_view().cursor, Cursor::new(2, 4));
        plain(&mut app, KeyCode::Esc);
        assert!(!app.active_view().search.open);
        assert_eq!(
            app.active_view().mode,
            Mode::Edit,
            "Esc closed the bar, not the editor"
        );
        plain(&mut app, KeyCode::F(3));
        assert_eq!(
            app.active_view().cursor,
            Cursor::new(0, 4),
            "wrapped to the first"
        );
        assert_eq!(app.status_message.as_deref(), Some("fox  (1/2)"));
        shift(&mut app, KeyCode::F(3));
        assert_eq!(app.active_view().cursor, Cursor::new(2, 4));
        // In the reader F3 scrolls instead.
        plain(&mut app, KeyCode::Esc);
        let mut reader = open_app("m9-find-read", &"fox\n\n".repeat(40));
        ctrl(&mut reader, 'f');
        keys(&mut reader, "fox");
        plain(&mut reader, KeyCode::Esc);
        plain(&mut reader, KeyCode::F(3));
        assert!(reader.active_view().scroll > 0);
        // With no search yet, F3 says so.
        let mut fresh = open_app("m9-find-none", "text\n");
        plain(&mut fresh, KeyCode::F(3));
        assert_eq!(
            fresh.status_message.as_deref(),
            Some("nothing to find: Ctrl-F first")
        );
    }

    #[test]
    fn tabs_and_windows_have_chords_and_function_keys() {
        let first = temp_markdown("m9-tab-a", "aaa\n");
        let second = temp_markdown("m9-tab-b", "bbb\n");
        let mut app = App::open_many_with(&[first, second], Config::default()).expect("open");
        assert_eq!(app.active, 1);
        key(&mut app, KeyCode::PageUp, KeyModifiers::CONTROL);
        assert_eq!(app.active, 0);
        key(&mut app, KeyCode::PageDown, KeyModifiers::CONTROL);
        assert_eq!(app.active, 1);
        alt(&mut app, KeyCode::Char('1'));
        assert_eq!(app.active, 0);
        // A split, the window keys, and closing.
        (app.screen_width, app.screen_height) = (80, 24);
        alt(&mut app, KeyCode::Char('r'));
        assert_eq!(app.tree.leaves_len(), 2);
        let focused = app.active;
        plain(&mut app, KeyCode::Tab);
        assert_ne!(app.active, focused);
        plain(&mut app, KeyCode::BackTab);
        assert_eq!(app.active, focused);
        alt(&mut app, KeyCode::Char('s'));
        assert_eq!(app.tree.leaves_len(), 3);
        assert!(!ctrl(&mut app, 'w'));
        assert_eq!(app.tree.leaves_len(), 2);
        // In the editor Tab is a tab, and the chords still switch.
        app.set_mode(Mode::Edit);
        plain(&mut app, KeyCode::Tab);
        assert!(app.active_buffer().text.starts_with('\t'));
        let before = app.active;
        key(&mut app, KeyCode::PageDown, KeyModifiers::CONTROL);
        assert_ne!(app.active, before);
    }

    #[test]
    fn the_overlays_take_the_arrows_and_their_own_chords() {
        let dir = tempfile::tempdir().expect("temp dir");
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("inner.md"), "inner\n").unwrap();
        let path = dir.path().join("host.md");
        std::fs::write(
            &path,
            "# Host\n\n[in](sub/inner.md) and [gone](nope.md) and helo\n",
        )
        .unwrap();
        let mut app = App::open_with(&path, Config::default()).expect("open");
        // The links list: Down moves, Alt-R follows into a split.
        ctrl(&mut app, 'l');
        plain(&mut app, KeyCode::Down);
        plain(&mut app, KeyCode::Up);
        assert_eq!(app.link_selection, 0);
        alt(&mut app, KeyCode::Char('r'));
        assert_eq!(app.tree.leaves_len(), 2);
        assert!(app.active_buffer().path.ends_with("inner.md"));
    }

    #[test]
    fn a_saved_session_no_longer_knows_a_keymap_and_the_flag_is_gone() {
        assert_eq!(
            resolve_args(&["--keymap".into(), "vim".into(), "a.md".into()]),
            ArgsAction::Usage
        );
        assert_eq!(
            resolve_args(&["-k".into(), "modeless".into(), "a.md".into()]),
            ArgsAction::Usage
        );
        assert!(!super::usage().contains("keymap"));
        assert!(super::usage().contains("Ctrl-Q"));
    }

    #[test]
    fn ctrl_question_mark_opens_the_help_which_scrolls_and_closes() {
        let mut app = open_app("help", "# Title\n");
        let pages = super::help_pages();
        for ch in ['?', '/', '7'] {
            ctrl(&mut app, ch);
            assert!(app.help_open, "Ctrl-{ch} opens the help");
            assert_eq!((app.help_page, app.help_scroll), (0, 0));
            plain(&mut app, KeyCode::Down);
            plain(&mut app, KeyCode::Down);
            assert_eq!(app.help_scroll, 2);
            plain(&mut app, KeyCode::PageDown);
            assert_eq!(app.help_scroll, 12);
            plain(&mut app, KeyCode::End);
            assert_eq!(app.help_scroll, pages[0].rows.len() - 1);
            plain(&mut app, KeyCode::Home);
            assert_eq!(app.help_scroll, 0);
            // The pages: Right and Tab forward, Left and Shift-Tab back,
            // wrapping, each page from its top.
            plain(&mut app, KeyCode::End);
            plain(&mut app, KeyCode::Right);
            assert_eq!((app.help_page, app.help_scroll), (1, 0));
            plain(&mut app, KeyCode::Tab);
            assert_eq!(app.help_page, 2);
            plain(&mut app, KeyCode::Left);
            plain(&mut app, KeyCode::BackTab);
            assert_eq!(app.help_page, 0);
            plain(&mut app, KeyCode::Left);
            assert_eq!(app.help_page, pages.len() - 1);
            plain(&mut app, KeyCode::Right);
            assert_eq!(app.help_page, 0);
            plain(&mut app, KeyCode::Esc);
            assert!(!app.help_open);
        }
        // From the editor too, and Ctrl-Q from the help still quits.
        app.set_mode(Mode::Edit);
        ctrl(&mut app, '?');
        assert!(app.help_open);
        assert!(ctrl(&mut app, 'q'));
    }

    #[test]
    fn the_help_closes_on_its_own_chord_and_scrolls_by_the_page() {
        // Ctrl-? toggles, in every spelling a terminal gives it; and once
        // the window has been drawn, End stops at the last page rather than
        // leaving one line in a box of blanks.
        let mut app = open_app("helpwin", "# Title\n");
        for ch in ['?', '/', '7'] {
            ctrl(&mut app, '?');
            assert!(app.help_open);
            ctrl(&mut app, ch);
            assert!(!app.help_open, "Ctrl-{ch} closes the help");
        }
        ctrl(&mut app, '?');
        app.help_rows = 10;
        let rows = super::help_pages()[0].rows.len();
        plain(&mut app, KeyCode::End);
        assert_eq!(app.help_scroll, rows - 10);
        plain(&mut app, KeyCode::Down);
        assert_eq!(app.help_scroll, rows - 10);
    }

    #[test]
    fn the_chords_that_replaced_the_palette_run_their_commands() {
        let mut app = open_app("chords12", "# Title\n\nBody.\n");
        plain(&mut app, KeyCode::F(4));
        assert!(app.stats_open);
        plain(&mut app, KeyCode::Esc);
        // The theme goes round: default, light, minimal, default.
        use crate::core::config::ThemeName;
        assert_eq!(app.config.theme, ThemeName::Default);
        alt(&mut app, KeyCode::Char('t'));
        assert_eq!(app.config.theme, ThemeName::Light);
        alt(&mut app, KeyCode::Char('t'));
        assert_eq!(app.config.theme, ThemeName::Minimal);
        alt(&mut app, KeyCode::Char('t'));
        assert_eq!(app.config.theme, ThemeName::Default);
        // Ctrl-C in the reader copies the page; emi's own copy holds it.
        ctrl(&mut app, 'c');
        assert!(
            app.clipboard
                .as_deref()
                .is_some_and(|text| text.contains("Body.")),
            "{:?}",
            app.clipboard
        );
        alt(&mut app, KeyCode::Char('c'));
        assert_eq!(app.clipboard.as_deref(), Some("# Title\n\nBody.\n"));
        // The window keys: split, make the first narrower, then equalize.
        alt(&mut app, KeyCode::Char('r'));
        let area = Rect::new(0, 1, 80, 23);
        let before = app.tree.rects(area)[0].1.width;
        key(
            &mut app,
            KeyCode::Left,
            KeyModifiers::ALT | KeyModifiers::SHIFT,
        );
        assert!(app.tree.rects(area)[0].1.width < before);
        alt(&mut app, KeyCode::Char('0'));
        assert_eq!(app.tree.rects(area)[0].1.width, before);
        alt(&mut app, KeyCode::Char('o'));
        assert_eq!(app.tree.leaves_len(), 1);
    }

    #[test]
    fn the_outline_marks_the_heading_being_read_and_a_click_jumps() {
        let body = "# One\n\n".to_string() + &"text\n\n".repeat(10) + "# Two\n\ntext\n\n# Three\n";
        let (mut app, path) = open_one("outline-follow", &body);
        assert!(app.outline_open);
        assert_eq!(app.current_heading(), Some(0));
        // Scrolled to the second heading's row, that heading is current.
        let two = app.active_buffer().doc.headings[1].row_index;
        let row = app
            .active_view()
            .layout
            .display_row_for_logical(two)
            .unwrap();
        app.active_view_mut().scroll = row;
        assert_eq!(app.current_heading(), Some(1));
        app.active_view_mut().scroll = row + 1;
        assert_eq!(app.current_heading(), Some(1));
        app.active_view_mut().scroll = 0;
        // A click on the panel's third entry jumps there without taking
        // the keys.
        let panel = Rect::new(60, 1, 20, 9);
        let pane = vec![(0, Rect::new(0, 1, 60, 9))];
        let mut only = frame(&pane, &[], 80);
        only.headings = Some(panel);
        press(&mut app, &only, 62, 4);
        assert_eq!(app.outline_selection, 2);
        assert!(app.active_view().scroll > row);
        assert!(!app.is_focused(Panel::Headings));
        // Tab into the panel starts at the heading being read.
        app.active_view_mut().scroll = 0;
        (app.screen_width, app.screen_height) = (80, 24);
        plain(&mut app, KeyCode::Tab);
        assert!(app.is_focused(Panel::Headings));
        assert_eq!(app.outline_selection, 0);
        plain(&mut app, KeyCode::Down);
        plain(&mut app, KeyCode::Enter);
        assert!(!app.is_focused(Panel::Headings));
        assert_eq!(app.active_view().scroll, row);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn every_menu_item_is_a_command_the_table_has() {
        for (index, (title, letter, items)) in super::MENUS.iter().enumerate() {
            assert!(
                title.to_lowercase().starts_with(*letter),
                "{title} and {letter}"
            );
            let mut labels = std::collections::HashSet::new();
            let mut after_rule = true;
            for item in *items {
                let MenuItem::Run(name, label) = item else {
                    assert!(!after_rule, "{title} has a rule with nothing above it");
                    after_rule = true;
                    continue;
                };
                after_rule = false;
                assert!(
                    Command::parse(name).is_some(),
                    "{name} in the {title} menu is not a command"
                );
                // A name, not a sentence: what milestone 20 was about.
                assert!(
                    label.split(' ').count() <= 3 && label.chars().count() <= 16,
                    "{label:?} in the {title} menu is too long for a menu"
                );
                assert!(label.starts_with(char::is_uppercase), "{label:?}");
                assert!(labels.insert(label), "{label:?} is in {title} twice");
            }
            assert!(!after_rule, "{title} ends with a rule");
            assert_eq!(super::menu_rows(index).len(), items.len());
        }
    }

    #[test]
    fn the_menus_open_move_run_and_close() {
        let mut app = open_app("menus", "# Title\n\nBody.\n");
        assert!(Config::default().menu, "the bar is on by default");
        // Alt-F opens File; Right goes to Edit; Left back; the same letter
        // closes; another letter switches.
        alt(&mut app, KeyCode::Char('f'));
        assert_eq!(app.menu.map(|m| m.index), Some(0));
        plain(&mut app, KeyCode::Right);
        assert_eq!(app.menu.map(|m| (m.index, m.selection)), Some((1, 0)));
        plain(&mut app, KeyCode::Left);
        assert_eq!(app.menu.map(|m| m.index), Some(0));
        alt(&mut app, KeyCode::Char('f'));
        assert!(app.menu.is_none());
        alt(&mut app, KeyCode::Char('v'));
        assert_eq!(app.menu.map(|m| m.index), Some(2));
        alt(&mut app, KeyCode::Char('h'));
        assert_eq!(app.menu.map(|m| m.index), Some(5));
        // A letter without Alt does nothing in a menu; Esc closes.
        plain(&mut app, KeyCode::Char('q'));
        assert_eq!(app.menu.map(|m| m.index), Some(5));
        plain(&mut app, KeyCode::Esc);
        assert!(app.menu.is_none());
        // F10 opens File; Down to the first item is the picker... the
        // View menu's first row is wrap: Enter runs it and closes.
        plain(&mut app, KeyCode::F(10));
        assert_eq!(app.menu.map(|m| m.index), Some(0));
        plain(&mut app, KeyCode::Right);
        plain(&mut app, KeyCode::Right);
        let before = app.active_view().wrap;
        plain(&mut app, KeyCode::Enter);
        assert!(app.menu.is_none());
        assert_eq!(app.active_view().wrap, !before);
        // Up from the top wraps to the bottom; Down from the bottom to the top.
        alt(&mut app, KeyCode::Char('h'));
        plain(&mut app, KeyCode::Up);
        assert_eq!(app.menu.map(|m| m.selection), Some(0));
        alt(&mut app, KeyCode::Char('e'));
        plain(&mut app, KeyCode::Up);
        assert_eq!(
            app.menu.map(|m| m.selection),
            Some(super::MENUS[1].2.len() - 1)
        );
        plain(&mut app, KeyCode::Down);
        assert_eq!(app.menu.map(|m| m.selection), Some(0));
        // Quit from the File menu asks, as Ctrl-Q does.
        plain(&mut app, KeyCode::Esc);
        app.set_mode(Mode::Edit);
        app.insert_char('X');
        app.set_mode(Mode::Reading);
        alt(&mut app, KeyCode::Char('f'));
        plain(&mut app, KeyCode::End);
        assert!(!plain(&mut app, KeyCode::Enter));
        assert!(app.confirm_quit);
    }

    #[test]
    fn the_moved_chords_still_do_what_they_did() {
        let mut app = open_app("moved", "---\ntitle: x\n---\n\n# Title\n\nBody.\n");
        let wrap = app.active_view().wrap;
        alt(&mut app, KeyCode::Char('z'));
        assert_eq!(app.active_view().wrap, !wrap);
        let collapsed = app.active_view().frontmatter_collapsed;
        alt(&mut app, KeyCode::Char('m'));
        assert_eq!(app.active_view().frontmatter_collapsed, !collapsed);
        alt(&mut app, KeyCode::Char('r'));
        assert_eq!(app.tree.leaves_len(), 2);
        // And the old letters open menus now.
        alt(&mut app, KeyCode::Char('w'));
        assert_eq!(app.menu.map(|m| m.index), Some(4));
    }

    #[test]
    fn a_press_on_the_bar_opens_a_menu_and_a_press_on_a_row_runs_it() {
        let (mut app, path) = open_one("menumouse", "# Title\n\nBody.\n");
        app.config.menu = true;
        let pane = vec![(0, Rect::new(0, 2, 80, 20))];
        let mut only = frame(&pane, &[], 80);
        // " File " starts at column 1 on the bar.
        press_at(&mut app, &only, 2, 0);
        assert_eq!(app.menu.map(|m| m.index), Some(0));
        // The frame carries the box the menu was drawn in; a press on its
        // fourth row is Save, and one on the rule above it is a miss.
        only.menu = Some(Rect::new(1, 1, 28, 17));
        press_at(&mut app, &only, 10, 4);
        assert!(app.menu.is_some());
        press_at(&mut app, &only, 10, 5);
        assert!(app.menu.is_none());
        assert!(app.status_message.as_deref().unwrap().starts_with("wrote"));
        // A press elsewhere with a menu open only closes it.
        press_at(&mut app, &only, 2, 0);
        assert!(app.menu.is_some());
        press_at(&mut app, &only, 61, 10);
        assert!(app.menu.is_none());
        assert_eq!(app.active_view().scroll, 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_help_names_every_key_the_command_table_has() {
        // And every command that has no key is on the Commands page, by
        // its `:` name, which is where it is generated from.
        let commands = &super::help_pages()[4];
        assert_eq!(commands.title, "Commands");
        for spec in Command::table() {
            if spec.keys.is_empty() && spec.name != "save-all" {
                assert!(
                    commands
                        .rows
                        .iter()
                        .any(|(key, _)| key == &format!(":{}", spec.name)),
                    "{} has no key and is not on the Commands page",
                    spec.name
                );
            }
            // `:q!` is a spelling on the command line, not a key.
            if spec.keys.is_empty() || spec.keys.starts_with(':') {
                continue;
            }
            // Four keys that differ by their arrow share a row.
            let keys = match spec.keys.rsplit_once('-') {
                Some((held @ "Alt-Shift", _)) => {
                    format!("{held} + an arrow")
                }
                _ => spec.keys.to_string(),
            };
            assert!(
                super::keys_help().contains(&keys),
                "{} is on {} and the help does not say so",
                spec.name,
                spec.keys
            );
        }
    }

    #[test]
    fn undo_and_redo_walk_the_buffers_history() {
        let mut app = open_app("undo", "ab\n");
        app.set_mode(Mode::Edit);
        // `A` jumps to the end of the line and drops into insert; each typed
        // character is its own step, so this is four edits.
        plain(&mut app, KeyCode::End);
        keys(&mut app, "ab");
        plain(&mut app, KeyCode::End);
        keys(&mut app, "ab");
        assert_eq!(app.active_buffer().text, "ababab\n");
        undo_times(&mut app, 1);
        assert_eq!(app.active_buffer().text, "ababa\n");
        undo_times(&mut app, 3);
        assert_eq!(app.active_buffer().text, "ab\n");
        // Every step is walked back, so there is a way forward.
        assert!(!app.active_buffer().history.can_undo());
        redo_times(&mut app, 1);
        assert_eq!(app.active_buffer().text, "aba\n");
        redo_times(&mut app, 3);
        assert_eq!(app.active_buffer().text, "ababab\n");
    }

    #[test]
    fn undoing_back_to_the_opened_text_clears_the_modified_flag() {
        let mut app = open_app("undo-clean", "ab\n");
        assert!(!app.active_buffer().modified);
        app.set_mode(Mode::Edit);
        plain(&mut app, KeyCode::End);
        keys(&mut app, "ab");
        plain(&mut app, KeyCode::End);
        keys(&mut app, "cd");
        assert_eq!(app.active_buffer().text, "ababcd\n");
        assert!(app.active_buffer().modified);
        undo_times(&mut app, 4);
        // The bytes are back to what the file holds, so the buffer is clean
        // again even though the history is not empty.
        assert_eq!(app.active_buffer().text, "ab\n");
        assert!(!app.active_buffer().modified);
    }

    #[test]
    fn a_new_edit_after_undo_drops_the_redo() {
        let mut app = open_app("undo-branch", "ab\n");
        app.set_mode(Mode::Edit);
        plain(&mut app, KeyCode::End);
        keys(&mut app, "ab");
        undo_times(&mut app, 3);
        assert_eq!(app.active_buffer().text, "ab\n");
        assert!(app.active_buffer().history.can_redo());
        plain(&mut app, KeyCode::End);
        keys(&mut app, "x");
        assert!(!app.active_buffer().history.can_redo());
        assert_eq!(app.active_buffer().text, "abx\n");
    }

    #[test]
    fn undo_restores_the_cursor_along_with_the_text() {
        let mut app = open_app("undo-cursor", "abcdef\n");
        app.set_mode(Mode::Edit);
        for _ in 0..3 {
            plain(&mut app, KeyCode::Right);
        }
        assert_eq!(app.active_view().cursor, Cursor::new(0, 3));
        // Shift-End selects the rest of the line; Delete takes it.
        shift(&mut app, KeyCode::End);
        plain(&mut app, KeyCode::Delete);
        assert_eq!(app.active_buffer().text, "abc\n");
        ctrl(&mut app, 'z');
        // The text comes back, and the caret to where it was when the
        // change was made: the end of the selection it had just drawn.
        assert_eq!(app.active_buffer().text, "abcdef\n");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 6));
    }

    #[test]
    fn the_history_is_per_buffer() {
        let first = temp_markdown("hist-a", "aaa\n");
        let second = temp_markdown("hist-b", "bbb\n");
        let mut app = App::open_many_with(&[first.clone(), second.clone()], Config::default())
            .expect("open both");
        app.set_mode(Mode::Edit);
        plain(&mut app, KeyCode::End);
        keys(&mut app, "c");
        assert_eq!(app.active_buffer().text, "bbbc\n");
        // The other file's history was never touched.
        assert_eq!(app.buffers[0].text, "aaa\n");
        assert!(app.buffers[0].history.is_empty());
        ctrl(&mut app, 'z');
        assert_eq!(app.active_buffer().text, "bbb\n");
    }

    #[test]
    fn the_command_line_parses_the_names_it_documents() {
        assert_eq!(Command::parse("w"), Some(Command::Save));
        assert_eq!(Command::parse(" wall "), Some(Command::SaveAll));
        assert_eq!(Command::parse("q"), Some(Command::Quit));
        assert_eq!(Command::parse("q!"), Some(Command::QuitForce));
        assert_eq!(Command::parse(""), None);
        assert_eq!(Command::parse("nonsense"), None);
        // Each command round-trips through the name it is typed as.
        for command in [
            Command::Save,
            Command::SaveAll,
            Command::Quit,
            Command::QuitForce,
        ] {
            assert_eq!(Command::parse(command.name()), Some(command));
        }
    }

    #[test]
    fn saving_writes_the_buffer_and_clears_the_marker() {
        let (mut app, path) = open_one("save", "before\n");
        app.set_mode(Mode::Edit);
        app.insert_char('X');
        assert!(app.active_buffer().modified);
        app.save_active();
        assert!(!app.active_buffer().modified);
        assert_eq!(std::fs::read_to_string(&path).expect("reread"), "Xbefore\n");
    }

    #[test]
    fn a_failed_write_keeps_the_buffer_dirty() {
        let mut app = open_app("save-fail", "text\n");
        // Point the buffer at a path that cannot be written.
        app.buffers[0].path = std::env::temp_dir().join("emi-no-such-dir/x.md");
        app.set_mode(Mode::Edit);
        app.insert_char('Z');
        assert!(!app.save_active());
        // The edit is still there and still unsaved.
        assert_eq!(app.active_buffer().text, "Ztext\n");
        assert!(app.active_buffer().modified);
    }

    #[test]
    fn the_command_line_saves_and_quits() {
        let mut app = open_app("cmd-w", "hello\n");
        app.set_mode(Mode::Edit);
        keys(&mut app, "X");
        assert!(app.active_buffer().modified);
        // In the editor a colon is a colon; the command line is the
        // reader's, so Esc first.
        plain(&mut app, KeyCode::Esc);
        let quit = plain(&mut app, KeyCode::Char(':'));
        assert!(!quit);
        keys(&mut app, "w");
        plain(&mut app, KeyCode::Enter);
        assert!(!app.active_buffer().modified);
    }

    #[test]
    fn an_unknown_command_is_reported_not_run() {
        let mut app = open_app("cmd-bad", "hello\n");
        dispatch(&mut app, KeyCode::Char(':'), KeyModifiers::NONE, 20);
        dispatch(&mut app, KeyCode::Char('z'), KeyModifiers::NONE, 20);
        dispatch(&mut app, KeyCode::Enter, KeyModifiers::NONE, 20);
        assert_eq!(app.status_message.as_deref(), Some("not a command"));
        assert!(app.command.is_none());
    }

    #[test]
    fn the_command_line_can_be_cancelled() {
        let mut app = open_app("cmd-esc", "hello\n");
        dispatch(&mut app, KeyCode::Char(':'), KeyModifiers::NONE, 20);
        dispatch(&mut app, KeyCode::Char('w'), KeyModifiers::NONE, 20);
        dispatch(&mut app, KeyCode::Esc, KeyModifiers::NONE, 20);
        assert!(app.command.is_none());
        assert!(app.command_text.is_empty());
    }

    #[test]
    fn quitting_a_clean_workspace_leaves_immediately() {
        let mut app = open_app("quit-clean", "hello\n");
        assert!(ctrl(&mut app, 'q'));
        assert!(!app.confirm_quit);
    }

    #[test]
    fn quitting_with_unsaved_edits_asks_first_and_names_the_files() {
        let mut app = open_app("quit-dirty", "hello\n");
        app.set_mode(Mode::Edit);
        app.insert_char('X');
        app.set_mode(Mode::Reading);
        let quit = ctrl(&mut app, 'q');
        assert!(!quit, "Ctrl-Q must not leave with edits in memory");
        assert!(app.confirm_quit);
        assert_eq!(app.quit_names.len(), 1);
        assert!(app.quit_names[0].ends_with(".md"));
    }

    #[test]
    fn answering_the_quit_prompt_with_w_writes_and_leaves() {
        let mut app = open_app("quit-write", "hello\n");
        let path = app.active_buffer().path.clone();
        app.set_mode(Mode::Edit);
        app.insert_char('X');
        app.set_mode(Mode::Reading);
        ctrl(&mut app, 'q');
        let quit = plain(&mut app, KeyCode::Char('s'));
        assert!(quit);
        assert_eq!(std::fs::read_to_string(&path).expect("reread"), "Xhello\n");
        assert!(!app.any_modified());
    }

    #[test]
    fn answering_the_quit_prompt_with_q_leaves_without_writing() {
        let mut app = open_app("quit-anyway", "hello\n");
        let path = app.active_buffer().path.clone();
        app.set_mode(Mode::Edit);
        app.insert_char('X');
        app.set_mode(Mode::Reading);
        ctrl(&mut app, 'q');
        let quit = plain(&mut app, KeyCode::Char('q'));
        assert!(quit);
        // The file still holds what it held before the session.
        assert_eq!(std::fs::read_to_string(&path).expect("reread"), "hello\n");
    }

    #[test]
    fn cancelling_the_quit_prompt_stays_in_the_session() {
        let mut app = open_app("quit-cancel", "hello\n");
        app.set_mode(Mode::Edit);
        app.insert_char('X');
        app.set_mode(Mode::Reading);
        dispatch(&mut app, KeyCode::Char('q'), KeyModifiers::NONE, 20);
        let quit = dispatch(&mut app, KeyCode::Esc, KeyModifiers::NONE, 20);
        assert!(!quit);
        assert!(!app.confirm_quit);
        // The edit is still there and still unsaved.
        assert_eq!(app.active_buffer().text, "Xhello\n");
        assert!(app.active_buffer().modified);
    }

    #[test]
    fn quitting_names_every_dirty_buffer() {
        let first = temp_markdown("q-a", "aaa\n");
        let second = temp_markdown("q-b", "bbb\n");
        let mut app =
            App::open_many_with(&[first, second.clone()], Config::default()).expect("open both");
        app.set_mode(Mode::Edit);
        // Edit only the second file.
        app.select_view(1);
        plain(&mut app, KeyCode::End);
        keys(&mut app, "X");
        app.set_mode(Mode::Reading);
        ctrl(&mut app, 'q');
        assert_eq!(app.quit_names.len(), 1);
        keys(&mut app, "s");
        assert_eq!(std::fs::read_to_string(&second).expect("reread"), "bbbX\n");
    }

    #[test]
    fn the_command_line_copies_the_rendered_document() {
        let mut app = open_app("copy-render", "# Title\n\nA paragraph of prose.\n");
        // `:` opens the line; the argument runs together with the verb.
        let run = |app: &mut App, text: &str| {
            dispatch(app, KeyCode::Char(':'), KeyModifiers::NONE, 20);
            for ch in text.chars() {
                dispatch(app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
            }
            dispatch(app, KeyCode::Enter, KeyModifiers::NONE, 20);
        };
        run(&mut app, "copy plain");
        let plain = app.clipboard_text().expect("copied").to_string();
        // The markup is gone but the words remain.
        assert!(plain.contains("Title"), "got {plain:?}");
        assert!(plain.contains("A paragraph of prose."), "got {plain:?}");
        assert!(!plain.contains('#'), "got {plain:?}");

        run(&mut app, "copy ansi");
        let ansi = app.clipboard_text().expect("copied").to_string();
        // The same text, carrying SGR sequences for the heading's colour:
        // since milestone 19 the default theme's peach, bold, underlined.
        assert!(ansi.contains("\x1b["), "got {ansi:?}");
        assert!(ansi.contains("Title"), "got {ansi:?}");
        let heading = ansi.split("Title").next().unwrap_or("");
        assert!(
            heading.contains("38;2;250;179;135") || heading.contains("38;5;"),
            "the heading's colour precedes it: {heading:?}"
        );
        assert!(
            heading.contains("\x1b[4m")
                || heading.contains(";4;")
                || heading.contains(";4m")
                || heading.contains("[4;"),
            "level one is underlined: {heading:?}"
        );

        run(&mut app, "copy source");
        let source = app.clipboard_text().expect("copied").to_string();
        assert_eq!(source, "# Title\n\nA paragraph of prose.\n");
    }

    #[test]
    fn copy_source_keeps_the_raw_markup() {
        let mut app = open_app("copy-src", "# Title\n\n- [ ] task\n");
        app.copy_source();
        assert_eq!(
            app.clipboard_text(),
            Some("# Title\n\n- [ ] task\n"),
            "the raw source is what a paste back into the file needs"
        );
    }

    #[test]
    fn paste_is_one_undoable_step_even_with_newlines() {
        let mut app = open_app("paste-undo", "end\n");
        app.set_mode(Mode::Edit);
        app.copy_text("one\ntwo\n", "test");
        app.clipboard_linewise = false;
        ctrl(&mut app, 'v');
        assert_eq!(app.active_buffer().text, "one\ntwo\nend\n");
        undo_times(&mut app, 1);
        assert_eq!(app.active_buffer().text, "end\n");
    }

    #[test]
    fn copying_a_selection_falls_back_to_the_line_when_nothing_is_selected() {
        let mut app = open_app("copy-line", "first\nsecond\n");
        app.set_mode(Mode::Edit);
        app.copy_selection();
        assert_eq!(app.clipboard_text(), Some("first\n"));
    }

    #[test]
    fn space_toggles_the_first_visible_task_and_writes_the_file() {
        let path = temp_markdown("task-toggle", "# List\n\n- [ ] first\n- [ ] second\n");
        let mut app = App::open(&path).expect("open");
        assert_eq!(app.visible_task(), Some(3));
        assert!(app.toggle_visible_task());
        assert_eq!(
            app.active_buffer().text,
            "# List\n\n- [x] first\n- [ ] second\n"
        );
        // The checkbox auto-wrote, so the file and the buffer agree.
        assert_eq!(
            std::fs::read_to_string(&path).expect("reread"),
            "# List\n\n- [x] first\n- [ ] second\n"
        );
        assert!(!app.active_buffer().modified);
    }

    #[test]
    fn a_second_toggle_puts_the_box_back() {
        let path = temp_markdown("task-toggle-2", "- [ ] only\n");
        let mut app = App::open(&path).expect("open");
        app.toggle_visible_task();
        app.toggle_visible_task();
        assert_eq!(app.active_buffer().text, "- [ ] only\n");
        assert_eq!(
            std::fs::read_to_string(&path).expect("reread"),
            "- [ ] only\n"
        );
    }

    #[test]
    fn a_task_below_the_viewport_is_not_the_one_toggled() {
        let mut app = open_app("task-scrolled", "- [ ] first\n- [ ] second\n- [ ] third\n");
        // A tight list renders one row per item, so scrolling past the first
        // task makes the second the topmost one on screen.
        app.active_view_mut().scroll = 1;
        assert_eq!(app.visible_task(), Some(2));
        app.toggle_visible_task();
        assert_eq!(
            app.active_buffer().text,
            "- [ ] first\n- [x] second\n- [ ] third\n"
        );
    }

    #[test]
    fn space_with_no_task_on_screen_changes_nothing() {
        let path = temp_markdown("task-none", "Just prose.\n\nMore prose.\n");
        let mut app = App::open(&path).expect("open");
        assert_eq!(app.visible_task(), None);
        assert!(!app.toggle_visible_task());
        assert_eq!(app.active_buffer().text, "Just prose.\n\nMore prose.\n");
        assert_eq!(
            std::fs::read_to_string(&path).expect("reread"),
            "Just prose.\n\nMore prose.\n"
        );
        assert_eq!(app.status_message.as_deref(), Some("no task in view"));
    }

    #[test]
    fn undoing_a_toggled_task_leaves_the_buffer_dirty_against_the_file() {
        let path = temp_markdown("task-undo", "- [ ] task\n");
        let mut app = App::open(&path).expect("open");
        app.toggle_visible_task();
        assert_eq!(
            std::fs::read_to_string(&path).expect("reread"),
            "- [x] task\n"
        );
        // The write already happened, so undoing the toggle locally puts the
        // buffer back out of step with the file until the next save.
        app.undo();
        assert_eq!(app.active_buffer().text, "- [ ] task\n");
        assert!(app.active_buffer().modified);
        assert_eq!(
            std::fs::read_to_string(&path).expect("reread"),
            "- [x] task\n"
        );
        // Saving settles it.
        app.save_active();
        assert_eq!(
            std::fs::read_to_string(&path).expect("reread"),
            "- [ ] task\n"
        );
        assert!(!app.active_buffer().modified);
    }

    #[test]
    fn the_toggle_is_one_undo_step() {
        let mut app = open_app("task-one-step", "- [ ] task\n");
        app.toggle_visible_task();
        // Undo comes from the editor, not the reader, so ask for it directly.
        app.undo();
        assert_eq!(app.active_buffer().text, "- [ ] task\n");
        app.redo();
        assert_eq!(app.active_buffer().text, "- [x] task\n");
    }

    #[test]
    fn the_reader_renders_the_toggled_box_immediately() {
        let mut app = open_app("task-render", "- [ ] task\n");
        let before = app.active_buffer().doc.rows.len();
        app.toggle_visible_task();
        // The render came from the new buffer, so the checkbox character moved.
        let rendered: String = app
            .active_buffer()
            .doc
            .rows
            .iter()
            .flat_map(|row| row.spans.iter())
            .filter(|span| span.role == Role::TaskList)
            .map(|span| span.text.clone())
            .collect();
        assert_eq!(rendered, "☑ ");
        assert_eq!(app.active_buffer().doc.rows.len(), before);
    }

    #[test]
    fn the_config_reaches_the_view_it_governs() {
        let path = temp_markdown("cfg-tab", "a\n\tindented\n");
        let config = Config {
            tab_width: 8,
            ..Config::default()
        };
        let mut app = App::open_with(&path, config).expect("open");
        assert_eq!(app.active_view().tab_width, 8);
        // The editor lays out with that width, so the tab is drawn across
        // eight cells rather than one.
        app.set_mode(Mode::Edit);
        app.move_cursor_vertical(1);
        app.live();
        let row_text: String = app
            .active_view()
            .pane_rows(1, 1)
            .iter()
            .flat_map(|row| row.spans.iter())
            .map(|span| span.text.as_str())
            .collect();
        assert_eq!(row_text, "        indented");
        // The caret's display column accounts for it too.
        app.set_mode(Mode::Edit);
        app.move_cursor_vertical(1);
        assert_eq!(app.active_view().cursor.col, 0);
    }

    #[test]
    fn wrap_off_in_the_config_is_the_default_for_new_views() {
        let path = temp_markdown("cfg-wrap", "# Title\n\nA long paragraph of prose.\n");
        let config = Config {
            wrap: false,
            ..Config::default()
        };
        let mut app = App::open_with(&path, config).expect("open");
        assert!(!app.active_view().wrap);
        // A view opened later gets the same default.
        let other = temp_markdown("cfg-wrap-2", "# Other\n");
        app.open_path(&other, 80).expect("open another");
        assert!(!app.active_view().wrap);
        // And Alt-Z still toggles this one view.
        alt(&mut app, KeyCode::Char('z'));
        assert!(app.active_view().wrap);
    }

    #[test]
    fn wrap_on_in_the_config_is_the_default_for_new_views() {
        let path = temp_markdown("cfg-wrap-on", "# Title\n");
        let app = App::open_with(&path, Config::default()).expect("open");
        assert!(app.active_view().wrap);
    }

    #[test]
    fn the_config_root_replaces_the_first_files_directory() {
        let tree = temp_tree(&["a.md", "nested/b.md"]);
        let notes = tree.join("nested/b.md");
        let root = tree.clone();
        let config = Config {
            root: Some(root),
            ..Config::default()
        };
        let app = App::open_with(&notes, config).expect("open");
        // Without the setting the root would be the nested directory.
        assert_eq!(app.root, std::fs::canonicalize(&tree).expect("canonical"));
    }

    #[test]
    fn without_a_config_root_the_first_files_directory_is_used() {
        let tree = temp_tree(&["a.md", "nested/b.md"]);
        let notes = tree.join("nested/b.md");
        let app = App::open_with(&notes, Config::default()).expect("open");
        assert_eq!(
            app.root,
            std::fs::canonicalize(tree.join("nested")).expect("canonical")
        );
    }

    #[test]
    fn the_quit_command_raises_the_prompt_rather_than_leaving() {
        let mut app = open_app("colon-quit", "# Title\n");
        app.set_mode(Mode::Edit);
        app.insert_char('X');
        app.set_mode(Mode::Reading);
        dispatch(&mut app, KeyCode::Char(':'), KeyModifiers::NONE, 20);
        for ch in "quit".chars() {
            dispatch(&mut app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
        assert!(!dispatch(&mut app, KeyCode::Enter, KeyModifiers::NONE, 20));
        assert!(app.confirm_quit, "quitting with edits must still ask");
    }

    #[test]
    fn the_colon_line_runs_a_command_by_name() {
        let mut app = open_app("parity-colon", "# Title\n");
        let before = app.active_view().wrap;
        dispatch(&mut app, KeyCode::Char(':'), KeyModifiers::NONE, 20);
        for ch in "toggle-wrap".chars() {
            dispatch(&mut app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
        dispatch(&mut app, KeyCode::Enter, KeyModifiers::NONE, 20);
        assert_eq!(app.active_view().wrap, !before);
    }

    #[test]
    fn a_config_binding_replaces_a_built_in_key() {
        let path = temp_markdown("bind-1", "# Title\n\nBody.\n");
        let config = Config {
            keys: Some(bindings(&[("reader", "down", "scroll-up")])),
            ..Config::default()
        };
        // Down scrolls down by default.
        let mut unbound = App::open_with(&path, Config::default()).expect("open");
        plain(&mut unbound, KeyCode::Down);
        assert_eq!(unbound.active_view().scroll, 1);
        // With the binding it scrolls up instead, so nothing moves.
        let mut app = App::open_with(&path, config).expect("open");
        plain(&mut app, KeyCode::Down);
        assert_eq!(app.active_view().scroll, 0);
    }

    #[test]
    fn the_two_modes_have_separate_bindings() {
        // Long enough that the viewport has somewhere to scroll to.
        let path = temp_markdown("bind-2", &"line\n".repeat(60));
        let config = Config {
            keys: Some(bindings(&[
                ("reader", "q", "top"),
                ("editor", "q", "bottom"),
            ])),
            ..Config::default()
        };
        let mut app = App::open_with(&path, config).expect("open");
        // While reading, `q` goes to the top rather than quitting.
        app.active_view_mut().scroll = 1;
        dispatch(&mut app, KeyCode::Char('q'), KeyModifiers::NONE, 20);
        assert_eq!(app.active_view().scroll, 0);

        // While typing, the same key means something else again.
        app.set_mode(Mode::Edit);
        app.active_view_mut().scroll = 0;
        dispatch(&mut app, KeyCode::Char('q'), KeyModifiers::NONE, 20);
        assert!(
            app.active_view().scroll > 0,
            "the insert binding should have run"
        );
    }

    #[test]
    fn a_binding_can_add_a_key_emi_did_not_have() {
        let path = temp_markdown("bind-3", &"line\n".repeat(60));
        let config = Config {
            keys: Some(bindings(&[("reader", "w", "bottom")])),
            ..Config::default()
        };
        let mut app = App::open_with(&path, config).expect("open");
        dispatch(&mut app, KeyCode::Char('w'), KeyModifiers::NONE, 20);
        assert!(app.active_view().scroll > 0, "the binding should have run");
    }

    #[test]
    fn a_chord_can_be_rebound_too() {
        let path = temp_markdown("bind-4", "# Title\n");
        let config = Config {
            keys: Some(bindings(&[("reader", "Alt-B", "stats")])),
            ..Config::default()
        };
        let mut app = App::open_with(&path, config).expect("open");
        dispatch(&mut app, KeyCode::Char('b'), KeyModifiers::ALT, 20);
        assert!(app.stats_open, "the binding should have opened stats");
        assert!(
            !app.files_open && !app.is_focused(Panel::Files),
            "the built-in key must not also run"
        );
    }

    #[test]
    fn a_binding_naming_an_unknown_command_is_ignored_rather_than_fatal() {
        // The config was valid when it was written; a command may have been
        // renamed since. That is not a reason to refuse to start.
        let path = temp_markdown("bind-5", "# Title\n");
        let config = Config {
            keys: Some(bindings(&[("reader", "down", "no-such-command")])),
            ..Config::default()
        };
        let mut app = App::open_with(&path, config).expect("open");
        // Falls through to the built-in key.
        plain(&mut app, KeyCode::Down);
        assert_eq!(app.active_view().scroll, 1);
    }

    #[test]
    fn a_config_file_with_an_unusable_key_is_rejected_at_load() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[keys.reader]\nqq = \"save\"\n").expect("write");
        let err = config::load_from(&path).expect_err("should reject");
        let message = err.to_string();
        assert!(message.contains("keys.reader"), "{message}");
        assert!(message.contains("qq"), "{message}");
    }

    #[test]
    fn a_config_file_with_valid_bindings_loads() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[keys.normal]\nj = \"scroll-up\"\nCtrl-S = \"save\"\n\n[keys.insert]\nesc = \"read\"\n",
        )
        .expect("write");
        let loaded = config::load_from(&path).expect("should load");
        let resolved = config::resolve_bindings(loaded.keys.as_ref().expect("keys")).expect("ok");
        assert_eq!(resolved.reader.len(), 2);
        assert_eq!(resolved.editor.len(), 1);
    }

    #[test]
    fn bindings_round_trip_through_serialization() {
        let parsed = config::parse(
            "[keys.normal]\nj = \"scroll-up\"\n",
            Path::new("config.toml"),
        )
        .expect("parse");
        let text = toml::to_string_pretty(&parsed).expect("serialize");
        assert_eq!(
            config::parse(&text, Path::new("config.toml")).expect("reparse"),
            parsed
        );
    }

    /// Build a `Bindings` from `(mode, key, command)` triples.
    fn bindings(entries: &[(&str, &str, &str)]) -> config::Bindings {
        let mut built = config::Bindings::default();
        for (mode, key, command) in entries {
            let table = if *mode == "editor" {
                &mut built.editor
            } else {
                &mut built.reader
            };
            table.insert((*key).to_string(), (*command).to_string());
        }
        built
    }

    #[test]
    fn a_session_round_trips_through_its_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("session.toml");
        let first = temp_markdown("sess-1", "# One\n\nbody\n");
        let second = temp_markdown("sess-2", "# Two\n\nbody\n");
        let mut app =
            App::open_many_with(&[first.clone(), second.clone()], Config::default()).expect("open");
        app.set_mode(Mode::Edit);
        // Line 1 of "# Two" is empty, so move down to the paragraph first -
        // moving right from an empty line correctly crosses to the next one.
        app.move_cursor_vertical(2);
        app.move_cursor_right();
        app.move_cursor_right();
        app.active_view_mut().scroll = 2;
        let session = app.capture_session(80, 24);

        config::save_session(&session, &path).expect("save");
        let loaded = config::load_session(&path)
            .expect("load")
            .expect("a session");
        assert_eq!(loaded, session, "a session must come back unchanged");

        // And into a fresh workspace.
        let mut restored = App::open(&first).expect("open for restore");
        let missing = restored.restore_session(loaded);
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(restored.buffers.len(), 2);
        assert_eq!(restored.buffers[1].path, second);
        assert_eq!(restored.active_view().cursor, Cursor::new(2, 2));
        assert_eq!(restored.active_view().scroll, 2);
    }

    #[test]
    fn a_missing_session_file_is_not_an_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nothing.toml");
        assert_eq!(config::load_session(&path).expect("load"), None);
    }

    #[test]
    fn a_corrupt_session_file_is_reported_rather_than_ignored() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("session.toml");
        std::fs::write(&path, "files = 3\n").expect("write");
        let err = config::load_session(&path).expect_err("should reject");
        assert!(err.to_string().contains("session.toml"), "{err}");
    }

    #[test]
    fn clearing_a_session_is_idempotent() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("session.toml");
        config::clear_session(&path).expect("clearing a missing session is fine");
        std::fs::write(&path, "files = []\n").expect("write");
        config::clear_session(&path).expect("clear");
        assert!(!path.exists());
    }

    #[test]
    fn a_file_deleted_since_the_session_was_saved_is_reported_not_fatal() {
        let present = temp_markdown("sess-here", "# Here\n");
        let gone = std::env::temp_dir().join("emi-definitely-not-here-session.md");
        let _ = std::fs::remove_file(&gone);
        let session = Session {
            files: vec![present.clone(), gone.clone()],
            views: vec![
                SessionView {
                    file: 0,
                    line: 1,
                    col: 0,
                    ..SessionView::default()
                },
                SessionView {
                    file: 1,
                    line: 1,
                    col: 0,
                    ..SessionView::default()
                },
            ],
            active: 0,
            windows: Vec::new(),
        };
        let mut app = App::open(&present).expect("open");
        let missing = app.restore_session(session);
        assert_eq!(missing.len(), 1, "the gone file is named");
        assert!(missing[0].contains("emi-definitely-not-here-session"));
        // The file that is still there was opened.
        assert_eq!(app.buffers.len(), 1);
        assert_eq!(app.buffers[0].path, present);
    }

    #[test]
    fn a_session_naming_only_deleted_files_restores_nothing_and_says_so() {
        let gone = std::env::temp_dir().join("emi-also-not-here.md");
        let _ = std::fs::remove_file(&gone);
        let session = Session {
            files: vec![gone],
            ..Session::default()
        };
        let present = temp_markdown("sess-fallback", "# Fallback\n");
        let mut app = App::open(&present).expect("open");
        assert_eq!(app.restore_session(session).len(), 1);
    }

    /// The text of a layout's rows, for telling the render from the source.
    fn layout_text(layout: &crate::core::layout::Layout) -> Vec<String> {
        layout
            .rows
            .iter()
            .map(|row| {
                row.spans
                    .iter()
                    .map(|span| span.text.as_str())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn only_the_search_bar_carries_a_slash() {
        // `paint_prompt` paints the search bar, the `:` line, a status
        // message and a confirmation. It used to prefix all four with `/`,
        // so `:wq` showed as `/:wq` and every status message as `/no task in
        // view`. The sigil is the caller's now, and only one caller has one.
        let mut search = super::SearchState {
            open: true,
            query: "needle".to_string(),
            pattern: crate::core::search::Pattern::new("needle"),
            matches: Vec::new(),
            cursor: 0,
        };
        assert_eq!(super::search_line(&search), "/needle");
        search.matches = vec![
            crate::core::search::SearchMatch {
                line: 1,
                byte_start: 0,
                byte_end: 6,
            },
            crate::core::search::SearchMatch {
                line: 2,
                byte_start: 0,
                byte_end: 6,
            },
        ];
        search.cursor = 1;
        assert_eq!(super::search_line(&search), "/needle  (2/2)");
        // A query that is not a regular expression yet says it is text.
        search.query = "need(".to_string();
        search.pattern = crate::core::search::Pattern::new("need(");
        assert_eq!(super::search_line(&search), "/need(  (literal)  (2/2)");
        search.matches.clear();
        assert_eq!(super::search_line(&search), "/need(  (literal)");
    }

    #[test]
    fn m_walks_the_images_and_names_their_paths() {
        let (mut app, _path) = open_one(
            "image-reveal",
            "![first](one.png)\n\nFiller.\n\n![second](two.png)\n",
        );
        app.relayout_view(0, 40);

        alt(&mut app, KeyCode::Char('i'));
        assert_eq!(
            app.status_message.as_deref(),
            Some("first -> one.png (1/2)")
        );

        alt(&mut app, KeyCode::Char('i'));
        assert_eq!(
            app.status_message.as_deref(),
            Some("second -> two.png (2/2)")
        );
        // And it scrolled the second placeholder into view.
        let row = app.buffers[0].doc.images[1].row;
        let expected = app
            .active_view()
            .layout
            .display_row_for_logical(row)
            .expect("the placeholder has a display row");
        assert_eq!(app.active_view().scroll, expected);

        // Then wraps.
        alt(&mut app, KeyCode::Char('i'));
        assert_eq!(
            app.status_message.as_deref(),
            Some("first -> one.png (1/2)")
        );
    }

    #[test]
    fn m_says_so_when_there_are_no_images() {
        let (mut app, _path) = open_one("image-none", "Just prose.\n");
        app.relayout_view(0, 40);
        alt(&mut app, KeyCode::Char('i'));
        assert_eq!(
            app.status_message.as_deref(),
            Some("no images in this file")
        );
    }

    #[test]
    fn f_jumps_to_a_footnote_definition_and_back() {
        // Wired end to end on purpose: the goldens paint a layout they chose
        // themselves, so only an app-level test proves the key reaches the
        // jump and the jump moves the pane.
        let (mut app, _path) = open_one(
            "footnote-jump",
            "A claim[^src] here.\n\nFiller.\n\nMore filler.\n\n[^src]: The source.\n",
        );
        app.relayout_view(0, 40);
        assert_eq!(app.active_view().scroll, 0);

        let definition = app.buffers[0].doc.footnotes[0]
            .definition_row
            .expect("the definition is on the page");
        let expected = app
            .active_view()
            .layout
            .display_row_for_logical(definition)
            .expect("the definition has a display row");

        // `footnote-jump`, which Alt-J runs since milestone 12.
        app.jump_footnote();
        assert_eq!(
            app.active_view().scroll,
            expected,
            "the jump goes to the definition"
        );

        app.jump_footnote();
        assert_eq!(app.active_view().scroll, 0, "and back to the reference");
    }

    #[test]
    fn the_pane_is_the_render_while_reading_and_shows_the_cursors_line_as_typed_while_editing() {
        // The whole reader shipped for five milestones painting raw source,
        // because the draw loop asked `mode != Mode::Edit` instead of
        // `mode.is_edit()`. The golden screens could not catch it: they call
        // `paint` with a layout they chose themselves, so they only ever
        // proved the renderer right, never that the app shows it.
        let path = temp_markdown("pane-layout", "# Title\n\nSome **bold** prose.\n");
        let mut app = App::open(&path).expect("open");

        let shown = |app: &mut App| {
            app.live();
            layout_text(&crate::core::layout::Layout::of(
                app.active_view().pane_rows(0, 20),
            ))
        };
        let reading = shown(&mut app);
        assert_eq!(reading, ["Title", "", "Some bold prose."]);

        app.set_mode(Mode::Edit);
        assert_eq!(shown(&mut app), ["# Title", "", "Some bold prose.", ""]);
        app.move_cursor_vertical(2);
        assert_eq!(shown(&mut app), ["Title", "", "Some **bold** prose.", ""]);

        // And back again, so leaving the editor restores the rendered view.
        app.set_mode(Mode::Reading);
        assert_eq!(shown(&mut app), reading);
    }

    #[test]
    fn a_restored_session_focuses_the_window_that_had_focus() {
        // Two views on one file: the mapping from saved view to restored view
        // is the only thing that can tell them apart, so a restore that
        // matched on the file would always land on the first of them.
        let only = temp_markdown("sess-focus", "# One\n\nalpha\n\nbeta\n");
        let mut app = App::open(&only).expect("open");
        (app.outline_open, app.files_open) = (false, false);
        app.split(SplitMode::SameView);
        assert_eq!(app.views.len(), 2);
        // A split leaves focus where it was, so move into the new pane; the
        // point of the test is that focus comes back to whichever pane had it.
        app.select_view(1);
        assert_eq!(app.active, 1);
        app.active_view_mut().scroll = 2;
        let session = app.capture_session(80, 24);
        assert_eq!(session.active, 1);

        let mut restored = App::open(&only).expect("open");
        assert!(restored.restore_session(session).is_empty());
        assert_eq!(restored.views.len(), 2);
        assert_eq!(restored.active, 1, "focus comes back to the second pane");
        assert_eq!(restored.active_view().scroll, 2);
    }

    #[test]
    fn a_saved_session_restores_a_split_layout() {
        let first = temp_markdown("sess-split-1", "# One\n");
        let second = temp_markdown("sess-split-2", "# Two\n");
        let mut app = App::open_many_with(&[first, second], Config::default()).expect("open");
        app.split(SplitMode::Split(Direction::SideBySide));
        // A split opens a new view, so there are now three views but only two
        // windows - the third is held as a tab.
        assert_eq!(app.views.len(), 3);
        let session = app.capture_session(80, 24);
        assert_eq!(session.windows.len(), 2, "both windows are recorded");
        assert_eq!(session.views.len(), 3, "every view is remembered");

        let again = App::open_many_with(
            &[session.files[0].clone(), session.files[1].clone()],
            Config::default(),
        )
        .expect("open");
        let mut restored = again;
        restored.restore_session(session);
        // Both windows are back, side by side.
        let mut leaves = Vec::new();
        restored.tree.leaves(&mut leaves);
        assert_eq!(leaves.len(), 2);
    }

    #[test]
    fn the_editor_toggles_between_the_reader_and_the_editor() {
        let (mut app, _path) = open_one("toggle", "# Title\n\nBody text.\n");
        assert!(!app.is_editing());
        app.toggle_mode();
        // Asking to edit this file drops straight into typing.
        assert!(app.is_editing());
        assert_eq!(app.active_view().mode, Mode::Edit);
        app.toggle_mode();
        assert!(!app.is_editing());
        assert_eq!(app.active_view().mode, Mode::Reading);
    }

    #[test]
    fn typing_lands_in_the_buffer_and_marks_it_modified() {
        let (mut app, path) = open_one("typing", "ab");
        app.set_mode(Mode::Edit);
        // Entering the editor lands on the reader's top line, column 0.
        assert_eq!(app.active_view().cursor, Cursor::new(0, 0));
        app.insert_char('x');
        assert_eq!(app.active_buffer().text, "xab");
        assert!(app.active_buffer().modified);
        assert_eq!(app.active_view().cursor, Cursor::new(0, 1));
        // The file on disk is untouched until an explicit save.
        assert_eq!(std::fs::read_to_string(&path).expect("reread"), "ab");
    }

    #[test]
    fn the_rendered_view_re_derives_from_the_buffer_not_the_disk() {
        let (mut app, path) = open_one("rederive", "# Old\n\nbody\n");
        app.set_mode(Mode::Edit);
        app.apply_edit(|text, cursor| crate::core::edit::insert_text(text, cursor, "# New\n\n"));
        // Nothing has rendered the edit until something is about to show it.
        assert!(app.active_buffer().stale);
        assert_eq!(app.active_buffer().text, "# New\n\n# Old\n\nbody\n");
        // Returning to the reader is what renders it, from the buffer. The
        // disk copy never entered the picture, and still says what it said.
        app.set_mode(Mode::Reading);
        assert!(!app.active_buffer().stale);
        let doc = &app.active_buffer().doc;
        let headings: Vec<&str> = doc.headings.iter().map(|h| h.text.as_str()).collect();
        assert_eq!(headings, vec!["New", "Old"]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Old\n\nbody\n");
    }

    #[test]
    fn a_reader_view_on_an_edited_buffer_is_rendered_before_the_frame() {
        // Two windows on one file, one editing and one reading. The reader
        // half has to show the edit on the next frame, and a buffer no reader
        // is looking at is left alone until one is.
        let (mut app, _path) = open_one("splitfresh", "# Old\n");
        app.split(SplitMode::Split(Direction::SideBySide));
        app.active = 0;
        app.set_mode(Mode::Edit);
        app.apply_edit(|text, cursor| crate::core::edit::insert_text(text, cursor, "# New\n"));
        assert!(app.active_buffer().stale);
        // The frame's first act.
        app.freshen_for_frame();
        assert!(
            !app.active_buffer().stale,
            "a reader view is on this buffer"
        );

        // The same edit with no reader view anywhere stays unrendered.
        let (mut lone, _path) = open_one("lonefresh", "# Old\n");
        lone.set_mode(Mode::Edit);
        lone.apply_edit(|text, cursor| crate::core::edit::insert_text(text, cursor, "x"));
        lone.freshen_for_frame();
        assert!(
            lone.active_buffer().stale,
            "nothing is looking at the render"
        );
        // Until an overlay, which is the reader's and reads it, opens.
        lone.stats_open = true;
        lone.freshen_for_frame();
        assert!(!lone.active_buffer().stale);
    }

    #[test]
    fn an_edit_that_changes_nothing_leaves_the_buffer_clean() {
        let (mut app, _path) = open_one("noop", "abc");
        app.set_mode(Mode::Edit);
        app.move_cursor_line_start();
        app.backspace();
        assert_eq!(app.active_buffer().text, "abc");
        assert!(!app.active_buffer().modified);
    }

    #[test]
    fn editing_keeps_what_is_shown_in_step_with_the_text() {
        let (mut app, _path) = open_one("sourcelayout", "one\ntwo");
        app.set_mode(Mode::Edit);
        app.move_cursor_vertical(1);
        app.insert_newline();
        // A third line now exists, and the editor's layout has a row for it.
        // The newline pushed "two" down, so the cursor rests on the new blank
        // line at index 1, which is now line index 2.
        assert_eq!(app.live().row_count(), 3);
        let view = app.active_view();
        assert_eq!(view.cursor, Cursor::new(2, 0));
        assert_eq!(app.active_buffer().text, "one\n\ntwo");
    }

    #[test]
    fn the_status_reports_the_cursor_and_the_mode() {
        let (mut app, _path) = open_one("status", "alpha\nbeta");
        app.set_mode(Mode::Edit);
        app.move_cursor_vertical(1);
        app.move_cursor_right();
        let clean = app.edit_status();
        assert_eq!(clean.line, 2);
        assert_eq!(clean.col, 2);
        assert_eq!(clean.total_lines, 2);
        assert_eq!(clean.mode, "EDIT");

        app.insert_char('!');
        let dirty = app.edit_status();
        assert_eq!(dirty.col, 3);
        assert_eq!(dirty.mode, "EDIT");
        // With a selection the status says so.
        shift(&mut app, KeyCode::Left);
        assert_eq!(app.edit_status().mode, "SELECT");
        plain(&mut app, KeyCode::Left);
        assert_eq!(app.edit_status().mode, "EDIT");
    }

    #[test]
    fn entering_the_editor_continues_from_where_the_reader_sat() {
        let (mut app, _path) = open_one("anchor", "# One\n\npara\n\n# Two\n\nmore\n");
        // Scroll the reader down two rendered rows before dropping in.
        app.active_view_mut().scroll = 2;
        app.set_mode(Mode::Edit);
        // The top rendered row carries a source line; the cursor follows it.
        let expected = app.active_view().layout.rows[2].source_line - 1;
        assert_eq!(app.active_view().cursor, Cursor::new(expected, 0));
        assert_eq!(app.active_view().scroll, expected);
    }

    #[test]
    fn switching_back_to_normal_leaves_the_edits_in_place() {
        let (mut app, _path) = open_one("survive", "# Title\n");
        app.set_mode(Mode::Edit);
        app.insert_char('x');
        app.set_mode(Mode::Edit);
        app.toggle_mode();
        assert_eq!(app.active_buffer().text, "x# Title\n");
        assert!(app.active_buffer().modified);
    }

    /// A fresh temp directory containing `spec` (a trailing `/` marks a dir).
    fn temp_tree(spec: &[&str]) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("emi-app-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create root");
        for item in spec {
            let path = root.join(item);
            if item.ends_with('/') {
                std::fs::create_dir_all(&path).expect("create dir");
            } else {
                std::fs::create_dir_all(path.parent().expect("parent")).expect("parent");
                std::fs::write(&path, "# x\n").expect("write");
            }
        }
        root
    }

    #[test]
    fn opening_a_second_file_makes_it_active() {
        let a = temp_markdown("a", "# A\n");
        let b = temp_markdown("b", "# B\n");
        let mut app = App::open(&a).expect("open a");
        assert_eq!(app.views.len(), 1);
        assert_eq!(app.active, 0);
        app.open_path(&b, 80).expect("open b");
        assert_eq!(app.buffers.len(), 2);
        assert_eq!(app.views.len(), 2);
        assert_eq!(app.active, 1);
        // Tab names include the pid/counter; assert by suffix instead.
        assert!(app.tab_names()[0].contains("-a-"));
        assert!(app.tab_names()[1].contains("-b-"));
        let _ = std::fs::remove_file(a);
        let _ = std::fs::remove_file(b);
    }

    #[test]
    fn reopening_an_open_file_switches_without_duplicating() {
        let a = temp_markdown("a", "# A\n");
        let b = temp_markdown("b", "# B\n");
        let mut app = App::open(&a).expect("open a");
        app.open_path(&b, 80).expect("open b");
        app.open_path(&a, 80).expect("reopen a");
        assert_eq!(app.buffers.len(), 2);
        assert_eq!(app.views.len(), 2);
        assert_eq!(app.active, 0);
        let _ = std::fs::remove_file(a);
        let _ = std::fs::remove_file(b);
    }

    #[test]
    fn closing_a_view_rehomes_the_active_index() {
        let a = temp_markdown("a", "# A\n");
        let b = temp_markdown("b", "# B\n");
        let mut app = App::open(&a).expect("open a");
        app.open_path(&b, 80).expect("open b");
        assert!(!app.close_active());
        assert_eq!(app.views.len(), 1);
        assert_eq!(app.buffers.len(), 1);
        assert_eq!(app.active, 0);
        assert!(app.tab_names()[0].contains("-a-"));
        let quit = app.close_active();
        assert!(quit, "closing the last view should ask the caller to quit");
        let _ = std::fs::remove_file(a);
        let _ = std::fs::remove_file(b);
    }

    #[test]
    fn splitting_creates_two_windows_on_the_same_buffer() {
        let a = temp_markdown("a", "# A\n");
        let mut app = App::open(&a).expect("open a");
        app.split(SplitMode::Split(crate::window::Direction::Stacked));
        assert_eq!(app.views.len(), 2);
        assert_eq!(app.views[0].buffer, app.views[1].buffer);
        let mut leaves = Vec::new();
        app.tree.leaves(&mut leaves);
        assert_eq!(leaves, vec![0, 1]);
        assert_eq!(app.active, 0, "the focused window keeps the active view");
        let _ = std::fs::remove_file(a);
    }

    #[test]
    fn tab_goes_round_the_windows_and_the_outline() {
        let a = temp_markdown("a", "# A\n");
        let mut app = App::open(&a).expect("open a");
        (app.screen_width, app.screen_height) = (100, 30);
        // Two windows stacked on the left, one beside them, the outline.
        app.files_open = false;
        app.split(SplitMode::Split(Direction::SideBySide));
        app.split(SplitMode::Split(Direction::Stacked));
        let (top, right, below) = (0, 1, 2);
        let tab = |app: &mut App| dispatch(app, KeyCode::Tab, KeyModifiers::NONE, 8);
        let back = |app: &mut App| dispatch(app, KeyCode::BackTab, KeyModifiers::SHIFT, 8);
        let at = |app: &App| (!app.is_focused(Panel::Headings)).then_some(app.active);
        let round = [Some(top), Some(below), Some(right), None, Some(top)];
        for pair in round.windows(2) {
            assert_eq!(at(&app), pair[0]);
            tab(&mut app);
            assert_eq!(at(&app), pair[1]);
        }
        for pair in round.windows(2).rev() {
            assert_eq!(at(&app), pair[1]);
            back(&mut app);
            assert_eq!(at(&app), pair[0]);
        }
        // From the editor Tab is typed, and Shift-Tab still leaves.
        app.select_view(below);
        app.set_mode(Mode::Edit);
        tab(&mut app);
        assert_eq!(at(&app), Some(below));
        assert!(app.active_buffer().text.contains('\t'));
        back(&mut app);
        assert_eq!(at(&app), Some(top));
        // Hidden, or on a screen with no room for it, the outline is no stop.
        for (width, open) in [(19, true), (100, false)] {
            (app.screen_width, app.outline_open) = (width, open);
            back(&mut app);
            assert_eq!(at(&app), Some(right));
            tab(&mut app);
            assert_eq!(at(&app), Some(top));
        }
        // F6 is nobody's key now.
        dispatch(&mut app, KeyCode::F(6), KeyModifiers::NONE, 8);
        assert_eq!(at(&app), Some(top));
        let _ = std::fs::remove_file(a);
    }

    #[test]
    fn an_overlay_covers_the_dividers_beside_its_window() {
        let window = Rect::new(20, 5, 10, 5);
        let left = Rect::new(19, 1, 1, 20);
        let right = Rect::new(30, 5, 1, 5);
        let over = |lines: &[Rect]| super::over_dividers(window, lines.iter());
        assert_eq!(over(&[left, right]), Rect::new(19, 5, 12, 5));
        assert_eq!(over(&[right]), Rect::new(20, 5, 11, 5));
        // One that stops short of the window, or is elsewhere, stays.
        let short = Rect::new(30, 5, 1, 3);
        assert_eq!(over(&[short, Rect::new(40, 1, 1, 20)]), window);
    }

    #[test]
    fn alt_shift_and_an_arrow_moves_the_windows_edge() {
        let a = temp_markdown("a", "# A\n");
        let mut app = App::open(&a).expect("open a");
        (app.screen_width, app.screen_height) = (100, 30);
        app.split(SplitMode::Split(Direction::SideBySide));
        let edge = |app: &App| app.tree.borders(app.areas(100, 30).tree)[0].x;
        let start = edge(&app);
        let press = |app: &mut App, key| {
            dispatch(app, key, KeyModifiers::ALT | KeyModifiers::SHIFT, 8);
        };
        press(&mut app, KeyCode::Right);
        assert!(edge(&app) > start);
        assert_eq!(app.active, 0, "it resizes and does not move the focus");
        app.select_view(1);
        press(&mut app, KeyCode::Left);
        assert_eq!(edge(&app), start);
        let _ = std::fs::remove_file(a);
    }

    #[test]
    fn the_screen_is_shared_out_with_nothing_over_the_edge() {
        let a = temp_markdown("a", "# A\n");
        let mut app = App::open(&a).expect("open a");
        for open in 0..8 {
            app.outline_open = open & 1 > 0;
            app.files_open = open & 2 > 0;
            app.swapped = open & 4 > 0;
            for width in 0..110u16 {
                for height in 0..12u16 {
                    let screen = Rect::new(0, 0, width, height);
                    let areas = app.areas(width, height);
                    let mut parts = vec![areas.tree];
                    parts.extend(areas.dividers.iter());
                    parts.extend(areas.files.into_iter().chain(areas.headings));
                    for part in parts.iter().copied().chain([areas.status]) {
                        assert_eq!(part.union(screen), screen, "{width}x{height}: {part:?}");
                    }
                    let used: u16 = parts.iter().map(|part| part.width).sum();
                    assert_eq!(used, width);
                    // The document keeps at least half of what the panels leave.
                    assert!(width < 20 || areas.tree.width >= width / 3);
                }
            }
        }
        let _ = std::fs::remove_file(a);
    }

    #[test]
    fn closing_a_window_focuses_a_survivor() {
        let a = temp_markdown("a", "# A\n");
        let mut app = App::open(&a).expect("open a");
        app.split(SplitMode::Split(crate::window::Direction::Stacked));
        app.select_view(1);
        assert_eq!(app.active, 1);
        assert!(!app.close_active());
        assert_eq!(app.views.len(), 1);
        assert_eq!(app.active, 0);
        // The tree collapsed back to a single leaf.
        let mut leaves = Vec::new();
        app.tree.leaves(&mut leaves);
        assert_eq!(leaves, vec![0]);
        let _ = std::fs::remove_file(a);
    }

    #[test]
    fn closing_a_window_drops_the_buffer_only_when_unused() {
        let a = temp_markdown("a", "# A\n");
        let mut app = App::open(&a).expect("open a");
        app.split(SplitMode::Split(crate::window::Direction::Stacked));
        // Both windows share one buffer: closing the second window keeps it.
        app.select_view(1);
        assert!(!app.close_active());
        assert_eq!(app.buffers.len(), 1);
        let _ = std::fs::remove_file(a);
    }

    #[test]
    fn other_windows_close_but_the_focused_view_survives() {
        let a = temp_markdown("a", "# A\n");
        let b = temp_markdown("b", "# B\n");
        let mut app = App::open(&a).expect("open a");
        app.open_path(&b, 80).expect("open b");
        app.split(SplitMode::Split(crate::window::Direction::Stacked));
        // views: 0=a, 1=b, 2=b; focus view 1 (b).
        app.select_view(1);
        app.keep_only();
        assert_eq!(app.views.len(), 1);
        assert_eq!(app.buffers.len(), 1, "unreferenced file a is dropped");
        assert!(app.tab_names()[0].contains("-b-"));
        assert_eq!(app.active, 0);
        let _ = std::fs::remove_file(a);
        let _ = std::fs::remove_file(b);
    }

    #[test]
    fn picker_lists_the_tree_and_opens_a_match() {
        let root = temp_tree(&["a.md", "sub/b.md", "notes.txt"]);
        let mut app = App::open(&root.join("a.md")).expect("open a");
        assert_eq!(app.root, root);
        app.open_picker();
        assert_eq!(app.picker.as_ref().unwrap().all.len(), 2, "only markdown");

        // Filter to the second file and open it.
        if let Some(picker) = &mut app.picker {
            picker.query = "b".to_string();
        }
        app.refresh_picker();
        assert_eq!(app.picker.as_ref().unwrap().results.len(), 1);
        app.picker_activate();
        assert!(app.picker.is_none(), "opening closes the picker");
        assert_eq!(app.buffers.len(), 2);
        assert!(app.active_buffer().path.ends_with("sub/b.md"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_picker_matches_under_the_root_and_not_the_root_itself() {
        // The root's own name is in every candidate, so a `b` in it let every
        // file match `b`; in a pty under a scratch directory with a hex name,
        // `brow` listed overview.md first and browser.md second.
        let root = temp_tree(&["bees/a.md", "bees/sub/b.md"]);
        let mut app = App::open(&root.join("bees/a.md")).expect("open a");
        assert!(app.root.ends_with("bees"));
        app.open_picker();
        if let Some(picker) = &mut app.picker {
            picker.query = "b".to_string();
        }
        app.refresh_picker();
        let results = app.picker.as_ref().unwrap().results.clone();
        assert_eq!(results.len(), 1, "a.md has no b of its own: {results:?}");
        assert!(results[0].ends_with("sub/b.md"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn naming_a_file_that_is_not_there_starts_it_and_the_save_makes_it() {
        let root = temp_tree(&["a.md"]);
        let new = root.join("plan.md");
        let mut app = App::open(&new).expect("open");
        assert!(app.is_editing() && app.active_buffer().text.is_empty());
        assert_eq!(app.root, std::fs::canonicalize(&root).unwrap());
        assert!(!app.any_modified() && !new.exists());
        // Quitting without a word leaves nothing behind.
        assert!(app.close_active() && !new.exists());
        app.insert_char('x');
        assert!(app.save_active() && app.save_as.is_none());
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "x");
        // From then on it is a file like any other.
        app.insert_char('y');
        assert!(app.save_active());
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "xy");
        assert_eq!(app.view_showing(&new), Some(0));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_started_file_does_not_write_over_one_that_turned_up() {
        let root = temp_tree(&["a.md"]);
        let new = root.join("plan.md");
        let mut app = App::open(&new).expect("open");
        app.insert_char('x');
        std::fs::write(&new, "theirs").unwrap();
        assert!(!app.save_active());
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "theirs");
        assert!(app.any_modified());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn several_names_open_what_is_there_and_start_what_is_not() {
        let root = temp_tree(&["a.md"]);
        let paths = [root.join("a.md"), root.join("b.md"), root.join("b.md")];
        let app = App::open_many(&paths).expect("open");
        assert_eq!(app.views.len(), 2, "the same new file is one tab");
        assert!(app.active_buffer().fresh && app.is_editing());
        // A folder that is not there is still an error, and named.
        let Err(why) = App::open(&root.join("no/such.md")) else {
            panic!("there is no folder for it");
        };
        assert!(why.contains("no such folder"), "{why}");
        assert!(App::open(&root.join("folder/")).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn links_overlay_lists_and_wraps() {
        let root = temp_tree(&["a.md", "b.md"]);
        std::fs::write(root.join("a.md"), "# A\n\nSee [b](b.md) and [[b]].\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        assert_eq!(app.active_links().len(), 2);
        app.open_links();
        assert!(app.links_open);
        assert_eq!(app.link_selection, 0);
        app.link_move(1);
        assert_eq!(app.link_selection, 1);
        app.link_move(1);
        assert_eq!(app.link_selection, 0, "wraps around");
        app.link_move(-1);
        assert_eq!(app.link_selection, 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn following_a_link_opens_the_file_in_the_focused_window() {
        let root = temp_tree(&["a.md", "b.md"]);
        std::fs::write(root.join("a.md"), "# A\n\nSee [b](b.md).\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.open_links();
        app.follow_link(super::SplitMode::SameView);
        assert!(!app.links_open, "following closes the overlay");
        assert_eq!(app.buffers.len(), 2);
        assert!(app.active_buffer().path.ends_with("b.md"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn following_a_link_into_a_split_adds_and_focuses_a_pane() {
        let root = temp_tree(&["a.md", "b.md"]);
        std::fs::write(root.join("a.md"), "# A\n\nSee [b](b.md).\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.follow_link(super::SplitMode::Split(
            crate::window::Direction::SideBySide,
        ));
        assert_eq!(app.views.len(), 2);
        let mut leaves = Vec::new();
        app.tree.leaves(&mut leaves);
        assert_eq!(leaves.len(), 2);
        assert!(app.active_buffer().path.ends_with("b.md"));
        assert_eq!(app.active, 1, "focus moves to the new pane");
        assert!(!app.links_open);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_missing_link_offers_to_create_and_creating_opens_it() {
        let root = temp_tree(&["a.md"]);
        std::fs::write(root.join("a.md"), "# A\n\nSee [[Brand New]].\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.open_links();
        app.follow_link(super::SplitMode::SameView);
        let pending = app.confirm_create.as_ref().expect("asks to create");
        assert!(pending.path.ends_with("Brand New.md"));
        assert!(!pending.path.exists(), "not created until confirmed");

        app.confirm_create_file();
        assert!(app.confirm_create.is_none());
        assert!(root.join("Brand New.md").exists(), "file was created");
        assert!(app.active_buffer().path.ends_with("Brand New.md"));
        assert!(
            app.status_message
                .as_deref()
                .is_some_and(|m| m.contains("Created"))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_external_link_is_reported_not_opened() {
        let root = temp_tree(&["a.md"]);
        std::fs::write(root.join("a.md"), "See <https://example.com>.\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.follow_link(super::SplitMode::SameView);
        assert_eq!(app.views.len(), 1, "external links open nothing");
        assert!(
            app.status_message
                .as_deref()
                .is_some_and(|m| m.contains("example.com"))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn copy_selected_link_reports_the_target_without_opening_it() {
        let root = temp_tree(&["a.md", "b.md"]);
        std::fs::write(root.join("a.md"), "# A\n\nSee [b](b.md).\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.open_links();
        app.copy_selected_link();
        assert_eq!(app.status_message.as_deref(), Some("Copied: b.md"));
        assert_eq!(app.views.len(), 1, "copying opens nothing");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cross_file_search_finds_and_opens_a_hit() {
        let root = temp_tree(&["a.md", "sub/b.md"]);
        std::fs::write(root.join("a.md"), "# A\n\nalpha body\n").expect("write");
        std::fs::write(root.join("sub/b.md"), "# B\n\nneedle here\nmore\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.open_file_search();
        app.file_search.as_mut().unwrap().query = "needle".to_string();
        app.refresh_file_search();
        let state = app.file_search.as_ref().unwrap();
        assert_eq!(state.hits.len(), 1);
        assert_eq!(state.hits[0].line, 3);

        app.file_search_activate();
        assert!(app.file_search.is_none(), "opening closes the overlay");
        assert!(app.active_buffer().path.ends_with("sub/b.md"));
        assert!(
            app.views[app.active].scroll > 0,
            "the view scrolled to the matching line"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cross_file_search_refreshes_on_each_query() {
        let root = temp_tree(&["a.md"]);
        std::fs::write(root.join("a.md"), "alpha\nbeta\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.open_file_search();
        app.refresh_file_search();
        assert_eq!(
            app.file_search.as_ref().unwrap().hits.len(),
            0,
            "empty query"
        );
        app.file_search.as_mut().unwrap().query = "beta".to_string();
        app.refresh_file_search();
        assert_eq!(app.file_search.as_ref().unwrap().hits.len(), 1);
        app.file_search_move(1);
        assert_eq!(app.file_search.as_ref().unwrap().selection, 0, "wraps");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn replace_lists_occurrences_across_open_files() {
        let root = temp_tree(&["a.md", "b.md"]);
        std::fs::write(root.join("a.md"), "cat\ncat\n").expect("write");
        std::fs::write(root.join("b.md"), "cat dog\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        let _ = app.open_path(&root.join("b.md"), 80);
        app.open_replace();
        app.replace.as_mut().unwrap().find = "cat".to_string();
        app.refresh_replace();
        let state = app.replace.as_ref().unwrap();
        assert_eq!(state.hits.len(), 3);
        assert_eq!(app.replace_file_count(), 2);
        assert_eq!(app.replace_checked_count(), 3);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn replace_writes_only_ticked_occurrences() {
        let root = temp_tree(&["a.md"]);
        std::fs::write(root.join("a.md"), "one cat two cat\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.open_replace();
        {
            let state = app.replace.as_mut().unwrap();
            state.find = "cat".to_string();
            state.replace = "dog".to_string();
        }
        app.refresh_replace();
        assert_eq!(app.replace.as_ref().unwrap().hits.len(), 2);

        // Untick the second occurrence, then confirm.
        app.replace.as_mut().unwrap().hits[1].checked = false;
        app.request_replace();
        assert!(app.confirm_replace);
        app.apply_replace();
        assert!(app.replace.is_none(), "applying closes the overlay");

        let text = std::fs::read_to_string(root.join("a.md")).expect("read back");
        assert_eq!(text, "one dog two cat\n");
        assert_eq!(app.active_buffer().text, "one dog two cat\n", "reloaded");
        assert!(
            app.status_message
                .as_deref()
                .is_some_and(|m| m.contains("Replaced 1"))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn replace_toggle_all_flips_every_hit() {
        let root = temp_tree(&["a.md"]);
        std::fs::write(root.join("a.md"), "x\nx\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.open_replace();
        app.replace.as_mut().unwrap().find = "x".to_string();
        app.refresh_replace();
        assert_eq!(app.replace_checked_count(), 2);
        app.replace_toggle_all();
        assert_eq!(app.replace_checked_count(), 0);
        app.replace_toggle_all();
        assert_eq!(app.replace_checked_count(), 2);
        app.replace_move(1);
        app.replace_toggle();
        assert_eq!(app.replace_checked_count(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    // -- milestone 14: the mouse reaches the overlays ------------------------

    /// The frame with an overlay's box in it.
    fn frame_over<'a>(
        leaves: &'a [(usize, Rect)],
        borders: &'a [Rect],
        width: u16,
        overlay: Rect,
    ) -> super::Frame<'a> {
        let mut frame = frame(leaves, borders, width);
        frame.overlay = Some(overlay);
        frame
    }

    /// One window filling an 80x10 screen under the tab row, with the box
    /// an overlay takes and the content rows inside it.
    fn one_pane() -> (Vec<(usize, Rect)>, Rect) {
        let area = Rect::new(0, 1, 80, 9);
        (vec![(0, area)], area)
    }

    #[test]
    fn a_click_on_a_list_row_selects_it_and_a_second_click_opens_it() {
        let root = temp_tree(&["a.md", "b.md", "c.md"]);
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.config.menu = false;
        app.open_picker();
        let results = app.picker.as_ref().unwrap().results.clone();
        assert_eq!(results.len(), 3);
        let (panes, area) = one_pane();
        let frame = frame_over(&panes, &[], 80, area);
        let inner = ui::inner(area);

        // The second row: the list starts at row 0 while the selection is
        // near the top, so the row under the pointer is the row's index.
        let press = MouseEventKind::Down(MouseButton::Left);
        dispatch_mouse(&mut app, mouse_at(press, inner.x + 3, inner.y + 1), &frame);
        assert_eq!(
            app.picker.as_ref().unwrap().selection,
            1,
            "the click selected"
        );
        assert_eq!(app.buffers.len(), 1, "and opened nothing");

        dispatch_mouse(&mut app, mouse_at(press, inner.x + 3, inner.y + 1), &frame);
        assert!(app.picker.is_none(), "the second click opened the file");
        assert_eq!(app.active_buffer().path, results[1]);

        // A row with nothing in it is not a click on anything.
        app.open_picker();
        dispatch_mouse(&mut app, mouse_at(press, inner.x, inner.y + 6), &frame);
        assert!(app.picker.is_some());
        assert_eq!(app.picker.as_ref().unwrap().selection, 0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_click_outside_an_overlay_closes_it_and_a_click_on_its_edge_does_nothing() {
        let root = temp_tree(&["a.md", "b.md"]);
        std::fs::write(root.join("a.md"), "# A\n\nSee [b](b.md) and [[b]].\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.config.menu = false;
        app.split(SplitMode::Split(Direction::SideBySide));
        app.active = 0;
        let (panes, borders) = two_panes();
        let frame = frame_over(&panes, &borders, 80, panes[0].1);
        let press = MouseEventKind::Down(MouseButton::Left);

        app.open_links();
        app.link_move(1);
        // On the box's left edge: inside the overlay, but no row.
        dispatch_mouse(&mut app, mouse_at(press, 0, 4), &frame);
        assert!(app.links_open, "the edge is not a row");
        assert_eq!(app.link_selection, 1, "and selected nothing else");
        // In the other window: outside the overlay.
        dispatch_mouse(&mut app, mouse_at(press, 60, 4), &frame);
        assert!(!app.links_open, "a press outside closes, as Esc does");
        assert_eq!(app.active, 0, "and does not move the focus behind it");

        // The links themselves: a press on the selected row follows it.
        app.open_links();
        let inner = ui::inner(panes[0].1);
        dispatch_mouse(&mut app, mouse_at(press, inner.x, inner.y), &frame);
        assert!(!app.links_open, "the selected row was followed");
        assert!(app.active_buffer().path.ends_with("b.md"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_stats_close_on_a_press_and_a_confirmation_ignores_the_mouse() {
        let (mut app, path) = open_one("stats-click", "# A\n\nSome words here.\n");
        let (panes, area) = one_pane();
        let frame = frame_over(&panes, &[], 80, area);
        let press = MouseEventKind::Down(MouseButton::Left);
        app.open_stats();
        assert!(app.stats_open);
        dispatch_mouse(&mut app, mouse_at(press, 40, 4), &frame);
        assert!(
            !app.stats_open,
            "any press closes the stats, as any key does"
        );

        // A question needs an answer: the quit prompt stands, and the press
        // did not reach the window behind it either.
        app.confirm_quit = true;
        dispatch_mouse(&mut app, mouse_at(press, 40, 4), &frame);
        assert!(app.confirm_quit);
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::ScrollDown, 40, 4),
            &frame,
        );
        assert_eq!(app.views[0].scroll, 0);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_click_on_a_help_tab_opens_that_page_and_one_outside_closes_the_help() {
        let (mut app, path) = open_one("help-click", "# A\n");
        let pages = help_pages();
        let screen = Rect::new(0, 0, 80, 24);
        let help_box = ui::help_box(screen, &pages);
        let panes = vec![(0, Rect::new(0, 1, 80, 23))];
        let frame = frame_over(&panes, &[], 80, help_box);
        let press = MouseEventKind::Down(MouseButton::Left);
        app.help_open = true;
        app.help_scroll = 3;

        // The second tab starts after the first title, its two spaces and
        // the gap, two columns in from the box's edge.
        let second = help_box.x + 2 + pages[0].title.chars().count() as u16 + 3;
        dispatch_mouse(&mut app, mouse_at(press, second, help_box.y + 1), &frame);
        assert_eq!(app.help_page, 1, "the tab's page");
        assert_eq!(app.help_scroll, 0, "from its top");

        // The same column one row down is the rule, not a tab.
        dispatch_mouse(&mut app, mouse_at(press, second, help_box.y + 2), &frame);
        assert_eq!(app.help_page, 1);
        assert!(app.help_open);

        // Above the box is outside it.
        dispatch_mouse(&mut app, mouse_at(press, second, help_box.y - 1), &frame);
        assert!(!app.help_open, "a press outside closes the help");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_wheel_moves_a_list_and_scrolls_the_help_and_stops_at_the_ends() {
        let root = temp_tree(&["a.md", "sub/b.md"]);
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.config.menu = false;
        let (panes, area) = one_pane();
        let frame = frame_over(&panes, &[], 80, area);
        let down = MouseEventKind::ScrollDown;
        let up = MouseEventKind::ScrollUp;

        app.open_picker();
        assert_eq!(app.picker.as_ref().unwrap().results.len(), 2);
        // Over the tab row, even: the overlay has the keys, so it has the
        // wheel wherever the pointer is.
        dispatch_mouse(&mut app, mouse_at(down, 10, 0), &frame);
        assert_eq!(app.picker.as_ref().unwrap().selection, 1);
        dispatch_mouse(&mut app, mouse_at(down, 10, 0), &frame);
        assert_eq!(
            app.picker.as_ref().unwrap().selection,
            1,
            "stops, where Down wraps"
        );
        dispatch_mouse(&mut app, mouse_at(up, 10, 0), &frame);
        dispatch_mouse(&mut app, mouse_at(up, 10, 0), &frame);
        assert_eq!(app.picker.as_ref().unwrap().selection, 0);
        assert_eq!(app.views[0].scroll, 0, "the window under it did not scroll");
        app.picker = None;

        app.help_open = true;
        app.help_rows = 5;
        let last = app.help_last_row();
        assert!(last > 1, "the first page is longer than five rows");
        dispatch_mouse(&mut app, mouse_at(down, 10, 4), &frame);
        assert_eq!(app.help_scroll, 1);
        for _ in 0..last + 5 {
            dispatch_mouse(&mut app, mouse_at(down, 10, 4), &frame);
        }
        assert_eq!(app.help_scroll, last, "as far as Down goes and no further");
        dispatch_mouse(&mut app, mouse_at(up, 10, 4), &frame);
        assert_eq!(app.help_scroll, last - 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_click_in_the_replace_list_selects_then_ticks_and_takes_the_keys() {
        let (mut app, path) = open_one("replace-click", "one two\none two\none two\n");
        app.open_replace();
        if let Some(state) = &mut app.replace {
            state.find = "two".to_string();
        }
        app.refresh_replace();
        assert_eq!(app.replace.as_ref().unwrap().hits.len(), 3);
        assert_eq!(app.replace.as_ref().unwrap().field, ReplaceField::Find);
        let (panes, area) = one_pane();
        let frame = frame_over(&panes, &[], 80, area);
        let inner = ui::inner(area);
        let press = MouseEventKind::Down(MouseButton::Left);

        dispatch_mouse(&mut app, mouse_at(press, inner.x + 1, inner.y + 2), &frame);
        let state = app.replace.as_ref().unwrap();
        assert_eq!(state.selection, 2, "the click selected the third hit");
        assert_eq!(
            state.field,
            ReplaceField::List,
            "and the keys went to the list"
        );
        assert!(state.hits[2].checked, "without ticking anything yet");

        dispatch_mouse(&mut app, mouse_at(press, inner.x + 1, inner.y + 2), &frame);
        let state = app.replace.as_ref().unwrap();
        assert!(!state.hits[2].checked, "the second click ticked it off");
        assert!(
            state.hits[0].checked && state.hits[1].checked,
            "and only it"
        );
        assert!(app.replace.is_some(), "and ran no replacement");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_triple_click_on_the_last_line_of_a_file_without_a_newline_takes_the_line() {
        // `Cursor::new(line + 1, 0).clamp(text)` on the last line is column
        // zero of that same line, and the selection was empty.
        let (mut app, path) = open_one("triple-last", "first\nlast line");
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        let t0 = std::time::Instant::now();
        for i in 0..3 {
            dispatch_mouse_at(
                &mut app,
                mouse_at(MouseEventKind::Down(MouseButton::Left), sc(2), sr(2)),
                &only,
                t0 + std::time::Duration::from_millis(i * 100),
            );
        }
        assert_eq!(
            selected(&app).as_deref(),
            Some("last line"),
            "the whole last line"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_click_below_the_last_line_puts_the_cursor_at_the_end_of_the_text() {
        let (mut app, path) = open_one("click-below", "first\nlast line");
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        // Row 7 is the pane's last content row; the text has two lines.
        press(&mut app, &only, 5, 7);
        assert_eq!(
            app.active_view().cursor,
            Cursor::new(1, 9),
            "the end of the text"
        );
        assert_eq!(app.active_view().anchor, None);
        assert!(
            matches!(app.drag, Some(Drag::Text { origin, .. }) if origin == Cursor::new(1, 9)),
            "and a drag starts there: {:?}",
            app.drag
        );
        // Dragging up from there selects back to the pointer.
        drag(&mut app, &only, 2, 1);
        assert_eq!(selected(&app).as_deref(), Some("rst\nlast line"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_drag_held_below_the_pane_keeps_scrolling_on_a_tick() {
        let long: String = (1..=40).map(|n| format!("line {n}\n")).collect();
        let (mut app, path) = open_one("drag-tick", &long);
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        press(&mut app, &only, 2, 1);
        // The pane shows eight rows; a drag to the row under it scrolls one.
        drag(&mut app, &only, 2, 9);
        assert_eq!(app.active_view().scroll, 1);
        assert!(
            matches!(
                app.drag,
                Some(Drag::Text {
                    pointer: Some((_, 10)),
                    ..
                })
            ),
            "the pointer is held past the edge: {:?}",
            app.drag
        );
        // Nothing arrives from the terminal; each tick scrolls one more.
        drag_tick(&mut app, &only);
        drag_tick(&mut app, &only);
        assert_eq!(app.active_view().scroll, 3);
        assert_eq!(app.active_view().cursor, Cursor::new(10, 2));
        assert_eq!(app.active_view().anchor, Some(Cursor::new(0, 2)));
        // Back inside the pane the drag is the pointer's again and a tick
        // moves nothing.
        drag(&mut app, &only, 2, 4);
        assert!(matches!(app.drag, Some(Drag::Text { pointer: None, .. })));
        drag_tick(&mut app, &only);
        assert_eq!(app.active_view().scroll, 3);
        assert_eq!(app.active_view().cursor, Cursor::new(6, 2));
        // A tick with the button up does nothing either.
        release(&mut app, &only, 2, 4);
        drag_tick(&mut app, &only);
        assert_eq!(app.drag, None);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_drag_after_a_double_click_grows_by_words_and_after_a_triple_click_by_lines() {
        let (mut app, path) = open_one("drag-words", "alpha beta gamma\ndelta epsilon\nzeta\n");
        app.set_mode(Mode::Edit);
        let pane = editor_pane();
        let only = frame(&pane, &[], 40);
        let t0 = std::time::Instant::now();
        let at = |app: &mut App, column, row, ms| {
            dispatch_mouse_at(
                app,
                mouse_at(MouseEventKind::Down(MouseButton::Left), sc(column), sr(row)),
                &only,
                t0 + std::time::Duration::from_millis(ms),
            );
        };
        // Two presses on `beta`, then a drag into `gamma`.
        at(&mut app, 7, 1, 0);
        at(&mut app, 7, 1, 100);
        assert_eq!(selected(&app).as_deref(), Some("beta"));
        assert!(matches!(
            app.drag,
            Some(Drag::Text {
                unit: Unit::Word,
                ..
            })
        ));
        drag(&mut app, &only, 13, 1);
        assert_eq!(selected(&app).as_deref(), Some("beta gamma"), "whole words");
        // Before the origin the selection turns around, from beta's end.
        drag(&mut app, &only, 2, 1);
        assert_eq!(selected(&app).as_deref(), Some("alpha beta"));
        // Onto the next line.
        drag(&mut app, &only, 8, 2);
        assert_eq!(selected(&app).as_deref(), Some("beta gamma\ndelta epsilon"));
        // Back inside the word that was double-clicked leaves it selected.
        drag(&mut app, &only, 9, 1);
        assert_eq!(selected(&app).as_deref(), Some("beta"));
        release(&mut app, &only, 9, 1);

        // Three presses on the second line, then a drag down and up.
        at(&mut app, 3, 2, 10_000);
        at(&mut app, 3, 2, 10_100);
        at(&mut app, 3, 2, 10_200);
        assert_eq!(selected(&app).as_deref(), Some("delta epsilon\n"));
        assert!(matches!(
            app.drag,
            Some(Drag::Text {
                unit: Unit::Line,
                ..
            })
        ));
        drag(&mut app, &only, 1, 3);
        assert_eq!(
            selected(&app).as_deref(),
            Some("delta epsilon\nzeta\n"),
            "whole lines"
        );
        drag(&mut app, &only, 10, 1);
        assert_eq!(
            selected(&app).as_deref(),
            Some("alpha beta gamma\ndelta epsilon\n")
        );
        drag(&mut app, &only, 0, 2);
        assert_eq!(selected(&app).as_deref(), Some("delta epsilon\n"));
        let _ = std::fs::remove_file(path);
    }

    // -- milestone 20: menu names, new and save as ----------------------------

    /// Replace what is in the Save As box and press `Enter`.
    fn name_it(app: &mut App, path: &str) -> bool {
        app.save_as.as_mut().expect("the box is open").line = Line::default();
        keys(app, path);
        plain(app, KeyCode::Enter)
    }

    #[test]
    fn save_as_writes_the_new_file_and_moves_the_tab_to_it() {
        let root = temp_tree(&["a.md", "sub/b.md"]);
        let mut app = App::open(&root.join("a.md")).expect("open");
        app.set_mode(Mode::Edit);
        keys(&mut app, "new ");
        let old = std::fs::read_to_string(root.join("a.md")).unwrap();
        plain(&mut app, KeyCode::F(12));
        let shown = app.save_as.as_ref().unwrap().line.text().to_string();
        assert!(Path::new(&shown).is_absolute() && shown.ends_with("a.md"));
        // The whole path is there to edit: into the folder, under a new name.
        for _ in 0.."a.md".len() {
            plain(&mut app, KeyCode::Backspace);
        }
        keys(&mut app, "sub/c.md");
        plain(&mut app, KeyCode::Enter);
        assert!(app.save_as.is_none(), "{:?}", app.status_message);
        let written = std::fs::read_to_string(root.join("sub/c.md")).unwrap();
        assert!(written.starts_with("new "));
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), old);
        assert!(app.active_buffer().path.ends_with("sub/c.md"));
        assert!(!app.any_modified());
        // From here on Ctrl-S is the new file's.
        keys(&mut app, "x");
        ctrl(&mut app, 's');
        assert!(app.save_as.is_none());
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), old);
        // And the old one can be opened again beside it.
        app.open_path(&root.join("a.md"), 80).expect("open a again");
        assert_eq!(app.buffers.len(), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn save_as_asks_before_replacing_and_refuses_what_cannot_be_a_file() {
        let root = temp_tree(&["a.md", "b.md", "c.md", "sub/d.md"]);
        std::fs::write(root.join("b.md"), "keep me\n").unwrap();
        let mut app = App::open(&root.join("a.md")).expect("open");
        app.open_path(&root.join("c.md"), 80).expect("open c");
        for (typed, why) in [
            ("", "type a file name"),
            ("sub", "folder"),
            ("new/", "folder"),
            ("no/such.md", "there is no folder"),
            ("a.md", "open in another tab"),
        ] {
            app.open_save_as();
            assert!(!name_it(&mut app, typed));
            assert!(app.save_as.is_some(), "{typed:?} closed the box");
            let said = app.status_message.clone().unwrap_or_default();
            assert!(said.contains(why), "{typed:?} said {said:?}");
        }
        // b.md is there: the first answer goes back to the name, unwritten.
        name_it(&mut app, "b.md");
        assert!(app.save_as.as_ref().unwrap().replacing.is_some());
        plain(&mut app, KeyCode::Enter);
        plain(&mut app, KeyCode::Char('n'));
        assert_eq!(app.save_as.as_ref().unwrap().line.text(), "b.md");
        let on_disk = || std::fs::read_to_string(root.join("b.md")).unwrap();
        assert_eq!(on_disk(), "keep me\n");
        plain(&mut app, KeyCode::Enter);
        plain(&mut app, KeyCode::Char('y'));
        assert!(app.save_as.is_none());
        assert_eq!(on_disk(), app.active_buffer().text);
        // The file's own name is an ordinary save, with nothing to ask.
        app.open_save_as();
        plain(&mut app, KeyCode::Enter);
        assert!(app.save_as.is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_new_file_is_on_no_disk_until_it_is_named() {
        let root = temp_tree(&["a.md"]);
        let mut app = App::open(&root.join("a.md")).expect("open");
        app.open_picker();
        ctrl(&mut app, 'n');
        assert!(app.picker.is_none() && app.is_editing());
        ctrl(&mut app, 'n');
        assert_eq!(app.tab_names(), ["a.md", "untitled.md", "untitled-2.md"]);
        assert!(!app.any_modified(), "an empty new file is nothing to lose");
        keys(&mut app, "- [ ] one");
        // Ticking a task and replacing both write a named file. Not this one.
        app.set_mode(Mode::Reading);
        assert!(app.toggle_task_on_line(1));
        assert!(app.save_as.is_none());
        app.open_replace();
        keys(&mut app, "one");
        plain(&mut app, KeyCode::Tab);
        keys(&mut app, "two");
        app.replace
            .as_mut()
            .unwrap()
            .hits
            .iter_mut()
            .for_each(|hit| hit.checked = true);
        app.apply_replace();
        assert_eq!(app.active_buffer().text, "- [x] two");
        assert!(app.any_modified());
        assert!(!root.join("untitled-2.md").exists());
        // Closing it would lose it, so that is refused, and Ctrl-S names it.
        assert!(!app.close_active());
        assert_eq!(app.views.len(), 3);
        ctrl(&mut app, 's');
        name_it(&mut app, "named.md");
        assert_eq!(
            std::fs::read_to_string(root.join("named.md")).unwrap(),
            "- [x] two"
        );
        assert!(app.active_buffer().named && !app.any_modified());
        app.undo();
        assert_eq!(app.active_buffer().text, "- [x] one", "undo survives it");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn save_all_and_quit_asks_for_each_name_and_then_quits() {
        let root = temp_tree(&["a.md"]);
        let mut app = App::open(&root.join("a.md")).expect("open");
        for text in ["one", "two"] {
            ctrl(&mut app, 'n');
            keys(&mut app, text);
        }
        assert!(!ctrl(&mut app, 'q'));
        assert!(!plain(&mut app, KeyCode::Char('s')));
        assert!(!name_it(&mut app, "one.md"), "the second still has no name");
        assert!(name_it(&mut app, "two.md"));
        assert_eq!(std::fs::read_to_string(root.join("one.md")).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(root.join("two.md")).unwrap(), "two");
        // Esc at the name calls the quit off; naming it later only saves.
        ctrl(&mut app, 'n');
        keys(&mut app, "three");
        ctrl(&mut app, 'q');
        plain(&mut app, KeyCode::Char('s'));
        plain(&mut app, KeyCode::Esc);
        ctrl(&mut app, 's');
        assert!(!name_it(&mut app, "three.md"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn emi_by_itself_is_an_empty_file_ready_to_type_in() {
        let root = temp_tree(&["a.md", "b.md", "untitled.md"]);
        let config = || Config {
            root: Some(root.clone()),
            ..Config::default()
        };
        let mut app = App::start_new(config());
        assert_eq!(app.tab_names(), ["untitled-2.md"], "never a file's name");
        assert!(app.is_editing());
        assert!(ctrl(&mut app, 'q'), "nothing typed, nothing to ask");
        // Untouched, it makes way for the file that is opened from it.
        app.open_path(&root.join("a.md"), 80).expect("open a");
        assert_eq!(
            (app.tab_names(), app.buffers.len()),
            (vec!["a.md".into()], 1)
        );
        app.open_path(&root.join("b.md"), 80).expect("open b");
        assert_eq!(app.tab_names(), ["a.md", "b.md"]);
        // From the middle of the list too, and only if nothing was typed.
        ctrl(&mut app, 'n');
        ctrl(&mut app, 'n');
        keys(&mut app, "kept");
        app.select_view(2);
        let index = app.open_path(&root.join("untitled.md"), 80).expect("open");
        assert_eq!(
            app.tab_names(),
            ["a.md", "b.md", "untitled.md", "untitled-3.md"]
        );
        assert!(app.buffers[index].path.ends_with("untitled.md"));
        assert_eq!(app.buffers[app.views[3].buffer].text, "kept");
        // Split in two, it stays for the other window.
        let mut app = App::start_new(config());
        app.split(SplitMode::Split(Direction::SideBySide));
        app.open_path(&root.join("a.md"), 80).expect("open a");
        assert_eq!(app.buffers.len(), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_save_as_box_has_every_key_and_the_mouse() {
        let (mut app, path) = open_one("save-as-keys", "# A\n");
        app.config.menu = true;
        app.open_save_as();
        for ch in ['q', 'w', 'n'] {
            assert!(!ctrl(&mut app, ch));
        }
        assert_eq!((app.views.len(), app.confirm_quit), (1, false));
        let (panes, _) = one_pane();
        let frame = frame(&panes, &[], 80);
        press_at(&mut app, &frame, 2, 0);
        assert!(app.menu.is_none() && app.save_as.is_some());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_view_menu_ticks_the_switches_that_are_on() {
        let mut app = open_app("ticks", "# A\n");
        app.screen_width = 120;
        let ticks = |app: &App| -> Vec<bool> {
            app.menu_rows(2)
                .iter()
                .filter_map(|row| match row {
                    ui::MenuRow::Item { check, .. } => *check,
                    ui::MenuRow::Rule => None,
                })
                .collect()
        };
        let before = ticks(&app);
        assert_eq!(before.len(), 4);
        alt(&mut app, KeyCode::Char('b'));
        // Shown, the panel has the keys; the rest are the document's.
        plain(&mut app, KeyCode::Esc);
        alt(&mut app, KeyCode::Char('z'));
        alt(&mut app, KeyCode::Char('m'));
        ctrl(&mut app, 't');
        let after: Vec<bool> = before.iter().map(|on| !on).collect();
        assert_eq!(ticks(&app), after);
    }

    #[test]
    fn a_menu_taller_than_the_screen_scrolls_to_its_selection() {
        assert_eq!(ui::menu_start(16, 15, 20), 0, "it fits");
        assert_eq!(ui::menu_start(16, 0, 6), 0);
        assert_eq!(ui::menu_start(16, 8, 6), 5);
        assert_eq!(ui::menu_start(16, 15, 6), 10, "no blank rows at the end");
    }

    // -- milestone 15: small things ------------------------------------------

    #[test]
    fn the_wheel_moves_an_open_menu_and_stops_at_its_ends() {
        let (mut app, path) = open_one("menu-wheel", "# A\n");
        app.config.menu = true;
        app.open_menu(0);
        let rows = super::MENUS[0].2.len();
        let (panes, _) = one_pane();
        let frame = frame(&panes, &[], 80);
        dispatch_mouse(&mut app, mouse_at(MouseEventKind::ScrollDown, 5, 5), &frame);
        assert_eq!(app.menu.unwrap().selection, 1);
        for _ in 0..2 {
            dispatch_mouse(&mut app, mouse_at(MouseEventKind::ScrollDown, 5, 5), &frame);
        }
        assert_eq!(app.menu.unwrap().selection, 4, "over the rule");
        for _ in 0..rows + 3 {
            dispatch_mouse(&mut app, mouse_at(MouseEventKind::ScrollDown, 5, 5), &frame);
        }
        assert_eq!(
            app.menu.unwrap().selection,
            rows - 1,
            "stops where Down wraps"
        );
        dispatch_mouse(&mut app, mouse_at(MouseEventKind::ScrollUp, 5, 5), &frame);
        assert_eq!(app.menu.unwrap().selection, rows - 2);
        assert_eq!(app.views[0].scroll, 0, "the window under it did not scroll");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_drag_over_a_list_moves_its_selection_and_the_release_opens_nothing() {
        let root = temp_tree(&["a.md", "b.md", "c.md"]);
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.config.menu = false;
        app.open_picker();
        let (panes, area) = one_pane();
        let frame = frame_over(&panes, &[], 80, area);
        let inner = ui::inner(area);
        let press = MouseEventKind::Down(MouseButton::Left);
        let drag = MouseEventKind::Drag(MouseButton::Left);
        let up = MouseEventKind::Up(MouseButton::Left);
        // A press on the first row, which is selected already, would open
        // it; dragging first means this press is a slide, and the test
        // presses on the second row to keep the picker open.
        dispatch_mouse(&mut app, mouse_at(press, inner.x, inner.y + 1), &frame);
        assert_eq!(app.picker.as_ref().unwrap().selection, 1);
        dispatch_mouse(&mut app, mouse_at(drag, inner.x, inner.y + 2), &frame);
        assert_eq!(
            app.picker.as_ref().unwrap().selection,
            2,
            "the row under the pointer"
        );
        dispatch_mouse(&mut app, mouse_at(drag, inner.x, inner.y + 6), &frame);
        assert_eq!(
            app.picker.as_ref().unwrap().selection,
            2,
            "an empty row is not a row"
        );
        dispatch_mouse(&mut app, mouse_at(drag, inner.x, inner.y), &frame);
        assert_eq!(app.picker.as_ref().unwrap().selection, 0);
        dispatch_mouse(&mut app, mouse_at(up, inner.x, inner.y), &frame);
        assert!(app.picker.is_some(), "a release opens nothing");
        assert_eq!(app.buffers.len(), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_help_scrolls_further_on_a_narrow_screen_where_its_rows_wrap() {
        let (mut app, path) = open_one("help-wrap", "# A\n");
        app.help_open = true;
        app.help_page = 4;
        app.help_rows = 5;
        app.screen_width = 120;
        app.screen_height = 50;
        let wide = app.help_last_row();
        let pages = help_pages();
        assert_eq!(
            wide,
            pages[4].rows.len() - 5,
            "nothing wraps on a wide screen"
        );
        app.screen_width = 40;
        app.screen_height = 24;
        let narrow = app.help_last_row();
        assert!(narrow > wide, "wrapped rows: {narrow} > {wide}");
        // The box the painter uses agrees about the count.
        let text_w = ui::help_text_width(ui::help_box(Rect::new(0, 0, 40, 24), &pages));
        assert_eq!(narrow, pages[4].wrapped(text_w).len() - 5);
        let _ = std::fs::remove_file(path);
    }

    // -- milestone 16: less frame --------------------------------------------

    #[test]
    fn the_tab_row_shows_only_while_a_tab_has_no_window() {
        let (mut app, path) = open_one("tab-row", "# A\n");
        assert_eq!(app.tab_height(), 0, "its name is on its window");
        app.split(SplitMode::Split(Direction::SideBySide));
        assert_eq!(app.tab_height(), 0, "each has a window with its name");
        app.new_file();
        assert_eq!(app.tab_height(), 1, "the file it covered is a tab");
        assert!(!app.close_active());
        // With no tab row a press on row 0 is not a tab press, and finds
        // no window either in a frame laid out from row 1.
        assert!(!app.close_active(), "not the last view");
        assert_eq!(app.views.len(), 1);
        let (panes, _) = one_pane();
        let frame = frame(&panes, &[], 80);
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 3, 0),
            &frame,
        );
        assert_eq!(app.active, 0);
        let _ = std::fs::remove_file(path);
    }

    // -- milestone 17: hardening -------------------------------------------

    /// A xorshift64, so a fuzz run is repeatable from its seed and a
    /// failure can be replayed.
    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Rng {
            Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
        }

        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }

        fn pick<T: Copy>(&mut self, items: &[T]) -> T {
            items[self.below(items.len())]
        }
    }

    /// The editor keys a fuzz may press: everything that moves or edits
    /// and nothing that reaches the disk, the clipboard or the quit
    /// prompt.
    fn random_editor_key(rng: &mut Rng) -> (KeyCode, KeyModifiers) {
        const CHARS: &[char] = &[
            'a', 'b', ' ', 'c', 'x', '\t', '-', '*', '#', '>', '[', ']', '(', ')', '`', 'é', '日',
            '👨', '\u{200d}', '0', '\n',
        ];
        const MODS: &[KeyModifiers] = &[
            KeyModifiers::NONE,
            KeyModifiers::SHIFT,
            KeyModifiers::CONTROL,
            KeyModifiers::CONTROL.union(KeyModifiers::SHIFT),
        ];
        match rng.below(10) {
            0..=3 => (KeyCode::Char(rng.pick(CHARS)), KeyModifiers::NONE),
            4 | 5 => (
                rng.pick(&[KeyCode::Left, KeyCode::Right, KeyCode::Up, KeyCode::Down]),
                rng.pick(MODS),
            ),
            6 => (
                rng.pick(&[
                    KeyCode::Home,
                    KeyCode::End,
                    KeyCode::PageUp,
                    KeyCode::PageDown,
                ]),
                rng.pick(&[KeyModifiers::NONE, KeyModifiers::SHIFT]),
            ),
            7 => (
                rng.pick(&[
                    KeyCode::Backspace,
                    KeyCode::Delete,
                    KeyCode::Enter,
                    KeyCode::Tab,
                ]),
                KeyModifiers::NONE,
            ),
            _ => (
                KeyCode::Char(rng.pick(&['a', 'k', 'z', 'y', 'z'])),
                KeyModifiers::CONTROL,
            ),
        }
    }

    /// The text every fuzz starts from: tabs, a wide character, an emoji
    /// cluster, an empty line and a line with no newline after it.
    const FUZZ_TEXT: &str = "# Title\n\n\tindented\ttabs\nwide 日本語 text and 👨‍👩‍👧 family\n\n- item\n- item two\n\n```rust\nfn x() {}\n```\nlast line";

    /// Every view's cursor and anchor inside its text, and the focus on a
    /// view that exists.
    fn check_invariants(app: &App, context: &dyn Fn() -> String) {
        assert!(
            app.active < app.views.len(),
            "focus off the end: {}",
            context()
        );
        for (index, view) in app.views.iter().enumerate() {
            let text = &app.buffers[view.buffer].text;
            assert_eq!(
                view.cursor.clamp(text),
                view.cursor,
                "view {index} cursor off the text: {}",
                context()
            );
            if let Some(anchor) = view.anchor {
                assert_eq!(
                    anchor.clamp(text),
                    anchor,
                    "view {index} anchor off the text: {}",
                    context()
                );
            }
        }
        if let Some(Drag::Text { view, .. }) = app.drag {
            assert!(
                view < app.views.len(),
                "drag names a view that is gone: {}",
                context()
            );
        }
    }

    #[test]
    fn random_editing_never_panics_and_undo_returns_to_the_start() {
        for seed in 0..150u64 {
            let (mut app, path) = open_one("fuzz-keys", FUZZ_TEXT);
            app.set_mode(Mode::Edit);
            let original = app.active_buffer().text.clone();
            let mut rng = Rng::new(seed);
            let mut log: Vec<(KeyCode, KeyModifiers)> = Vec::new();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                for _ in 0..300 {
                    let (code, modifiers) = random_editor_key(&mut rng);
                    log.push((code, modifiers));
                    dispatch(&mut app, code, modifiers, 8);
                    check_invariants(&app, &|| format!("seed {seed} after {log:?}"));
                }
            }));
            assert!(outcome.is_ok(), "seed {seed} panicked after {log:?}");
            undo_times(&mut app, 400);
            assert_eq!(
                app.active_buffer().text,
                original,
                "seed {seed}: undo did not return to the start after {log:?}"
            );
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn random_clicks_never_panic_whatever_is_open() {
        let root = temp_tree(&["a.md", "sub/b.md", "c.md"]);
        std::fs::write(
            root.join("a.md"),
            FUZZ_TEXT.replace("- item two", "- [link](c.md) and [[b]]"),
        )
        .expect("write");
        for seed in 0..100u64 {
            let mut app = App::open(&root.join("a.md")).expect("open a");
            app.config.menu = true;
            app.split(SplitMode::Split(Direction::SideBySide));
            (app.screen_width, app.screen_height) = (80, 24);
            let help_box = ui::help_box(Rect::new(0, 0, 80, 24), &help_pages());
            let mut rng = Rng::new(seed);
            let mut log: Vec<String> = Vec::new();
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut now = std::time::Instant::now();
                for _ in 0..300 {
                    // Every so often a key opens or closes something, so the
                    // mouse meets every overlay and the editor.
                    if rng.below(6) == 0 {
                        let (code, modifiers) = match rng.below(18) {
                            // Never `y`, nor `Left`, which leaves the tree.
                            15 => (KeyCode::F(2), KeyModifiers::NONE),
                            16 => (KeyCode::Char('p'), KeyModifiers::ALT),
                            17 => (KeyCode::Delete, KeyModifiers::NONE),
                            11 => (KeyCode::BackTab, KeyModifiers::SHIFT),
                            12 => (KeyCode::Tab, KeyModifiers::NONE),
                            13 => (KeyCode::Down, KeyModifiers::ALT | KeyModifiers::SHIFT),
                            14 => (KeyCode::Char('t'), KeyModifiers::CONTROL),
                            9 => (KeyCode::Char('n'), KeyModifiers::CONTROL),
                            10 => (KeyCode::F(12), KeyModifiers::NONE),
                            0 => (KeyCode::Char('o'), KeyModifiers::CONTROL),
                            1 => (KeyCode::Char('l'), KeyModifiers::CONTROL),
                            2 => (KeyCode::Char('b'), KeyModifiers::ALT),
                            3 => (KeyCode::Char('?'), KeyModifiers::CONTROL),
                            4 => (KeyCode::Char('f'), KeyModifiers::ALT),
                            5 => (KeyCode::Enter, KeyModifiers::NONE),
                            6 => (KeyCode::Esc, KeyModifiers::NONE),
                            7 => (KeyCode::Char('r'), KeyModifiers::ALT),
                            _ => (KeyCode::Char('w'), KeyModifiers::CONTROL),
                        };
                        if dispatch(&mut app, code, modifiers, 8) {
                            // The last window closed: the loop would quit.
                            return;
                        }
                        log.push(format!(
                            "key {code:?} {modifiers:?} -> active {} of {}",
                            app.active,
                            app.views.len()
                        ));
                        check_invariants(&app, &|| format!("seed {seed} after {log:?}"));
                        continue;
                    }
                    let kind = match rng.below(7) {
                        6 => MouseEventKind::Down(MouseButton::Right),
                        0 | 1 => MouseEventKind::Down(MouseButton::Left),
                        2 => MouseEventKind::Drag(MouseButton::Left),
                        3 => MouseEventKind::Up(MouseButton::Left),
                        4 => MouseEventKind::ScrollDown,
                        _ => MouseEventKind::ScrollUp,
                    };
                    let column = rng.below(80) as u16;
                    let row = rng.below(24) as u16;
                    // Mostly quick presses, so double- and triple-clicks arise.
                    now +=
                        std::time::Duration::from_millis(if rng.below(3) == 0 { 1000 } else { 50 });
                    let menu = app.menu.map(|menu| {
                        ui::menu_box(
                            Rect::new(0, 0, 80, 24),
                            0,
                            &super::menu_titles(),
                            menu.index,
                            &super::menu_rows(menu.index),
                        )
                    });
                    // The frame is laid out from the tree as it is now, as
                    // the loop lays it out before every event.
                    let areas = app.areas(80, 24);
                    let tree_area = areas.tree;
                    let (panes, borders) = app.tree.layout(tree_area);
                    let active_area = panes
                        .iter()
                        .find(|(view, _)| *view == app.active)
                        .map_or(tree_area, |(_, area)| *area);
                    let overlay = app.overlay_box(active_area, help_box);
                    if let Some(area) = areas.files {
                        app.sync_files(ui::pane_inner(area).height as usize);
                    }
                    let file_menu = app.file_menu().map(|menu| {
                        let rows = app.files_mut().menu_rows();
                        ui::menu_box_at(Rect::new(0, 0, 80, 24), menu.at.0, menu.at.1, &rows)
                    });
                    let frame = super::Frame {
                        width: 80,
                        tree: tree_area,
                        leaves: &panes,
                        borders: &borders,
                        files: areas.files,
                        headings: areas.headings,
                        file_menu,
                        menu,
                        overlay,
                    };
                    let mut event = mouse_at(kind, column, row);
                    if rng.below(8) == 0 {
                        event.modifiers = KeyModifiers::SHIFT;
                    }
                    if dispatch_mouse_at(&mut app, event, &frame, now) {
                        // A menu item quit: the loop would stop here.
                        return;
                    }
                    log.push(format!(
                        "{kind:?} at {column},{row} -> active {} of {}",
                        app.active,
                        app.views.len()
                    ));
                    check_invariants(&app, &|| format!("seed {seed} after {log:?}"));
                }
            }));
            assert!(outcome.is_ok(), "seed {seed} panicked after {log:?}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// `cargo test --release --lib large_file_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn large_file_timing() {
        let mut body = String::new();
        for i in 0..20_000 {
            body.push_str(&format!("## Section {i}\n\nA paragraph of prose that wraps at a hundred columns, with *emphasis*, a [link](x.md) and `code` in it, going on for long enough to need a second row.\n\n- one\n- two\n\n```rust\nfn f{i}() -> usize {{ {i} }}\n```\n\n"));
        }
        let lines = body.lines().count();
        let path = temp_markdown("large", &body);
        let t = std::time::Instant::now();
        let mut app = App::open(&path).expect("open");
        app.config.menu = false;
        let opened = t.elapsed();
        let t = std::time::Instant::now();
        app.relayout_view(0, 100);
        let laid_out = t.elapsed();
        let t = std::time::Instant::now();
        for _ in 0..50 {
            dispatch(&mut app, KeyCode::PageDown, KeyModifiers::NONE, 40);
        }
        let paged = t.elapsed();
        let t = std::time::Instant::now();
        dispatch(&mut app, KeyCode::Home, KeyModifiers::NONE, 40);
        app.set_mode(Mode::Edit);
        let entered = t.elapsed();
        let t = std::time::Instant::now();
        for _ in 0..50 {
            dispatch(&mut app, KeyCode::Char('x'), KeyModifiers::NONE, 40);
        }
        let typed = t.elapsed();
        let t = std::time::Instant::now();
        undo_times(&mut app, 50);
        let undone = t.elapsed();
        let t = std::time::Instant::now();
        app.set_mode(Mode::Reading);
        app.relayout_view(0, 100);
        let back = t.elapsed();
        println!(
            "{lines} lines: open {opened:?}; layout at 100 {laid_out:?}; 50 PgDn {paged:?}; enter editor {entered:?}; 50 chars {typed:?}; 50 undos {undone:?}; back to the reader {back:?}"
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn undo_drops_the_selection_and_an_edit_settles_the_other_window_on_the_file() {
        // Found by the key fuzz: Shift-Up then Ctrl-Z left the anchor on a
        // column the restored line no longer had.
        let (mut app, path) = open_one("undo-anchor", "abc\nlonger line\n");
        app.set_mode(Mode::Edit);
        key(&mut app, KeyCode::Down, KeyModifiers::NONE);
        key(&mut app, KeyCode::End, KeyModifiers::NONE);
        keys(&mut app, "XYZ");
        key(&mut app, KeyCode::Up, KeyModifiers::SHIFT);
        assert!(app.active_view().anchor.is_some());
        undo_times(&mut app, 3);
        assert_eq!(app.active_buffer().text, "abc\nlonger line\n");
        assert_eq!(app.active_view().anchor, None, "undo drops the selection");
        let cursor = app.active_view().cursor;
        assert_eq!(cursor.clamp(&app.active_buffer().text), cursor);

        // A second window on the same file, its cursor and anchor on the
        // long line; deleting that line from the first window pulls them
        // back. The split leaves the keys with the first window.
        app.split(SplitMode::Split(Direction::SideBySide));
        let second = 1;
        assert_eq!(app.active, 0);
        app.views[second].cursor = Cursor::new(1, 11);
        app.views[second].anchor = Some(Cursor::new(1, 5));
        app.views[0].cursor = Cursor::new(1, 0);
        app.views[0].anchor = None;
        ctrl(&mut app, 'k');
        ctrl(&mut app, 'k');
        assert_eq!(app.active_buffer().text, "abc\n");
        let text = app.active_buffer().text.clone();
        let view = &app.views[second];
        assert_eq!(
            view.cursor.clamp(&text),
            view.cursor,
            "the other window's cursor is inside the text"
        );
        assert!(
            view.anchor
                .is_none_or(|a| a.clamp(&text) == a && a != view.cursor)
        );
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn closing_a_window_ends_a_drag_over_it() {
        // Found by the mouse fuzz: a press in a window, Ctrl-W, and the
        // drag still named the window's old index.
        let (mut app, path) = open_one("close-drag", "first line\nsecond line\n");
        app.split(SplitMode::Split(Direction::SideBySide));
        app.active = 1;
        app.set_mode(Mode::Edit);
        let (panes, borders) = two_panes();
        let only = frame(&panes, &borders, 80);
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 45, 3),
            &only,
        );
        assert!(matches!(app.drag, Some(Drag::Text { view: 1, .. })));
        assert!(!app.close_active());
        assert_eq!(app.drag, None);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn quitting_from_a_menu_by_mouse_quits() {
        // Found by the mouse fuzz: the last window's `close` from the Window
        // menu emptied the views and the loop went on drawing them.
        let (mut app, path) = open_one("menu-quit", "# A\n");
        app.config.menu = true;
        let screen = Rect::new(0, 0, 80, 24);
        let (panes, _) = one_pane();
        let window = super::MENUS
            .iter()
            .position(|(name, _, _)| *name == "Window")
            .unwrap();
        let close = super::MENUS[window]
            .2
            .iter()
            .position(|item| *item == MenuItem::Run("close-window", "Close"))
            .unwrap();
        app.open_menu(window);
        let area = ui::menu_box(
            screen,
            0,
            &super::menu_titles(),
            window,
            &super::menu_rows(window),
        );
        let mut frame = frame(&panes, &[], 80);
        frame.menu = Some(area);
        let press = MouseEventKind::Down(MouseButton::Left);
        let quit = dispatch_mouse(
            &mut app,
            mouse_at(press, area.x + 1, area.y + 1 + close as u16),
            &frame,
        );
        assert!(quit, "the last window closed: the loop must stop");

        // `quit` from the File menu, with nothing unsaved.
        let (mut app, path2) = open_one("menu-quit-2", "# A\n");
        app.config.menu = true;
        let quit_row = super::MENUS[0]
            .2
            .iter()
            .position(|item| *item == MenuItem::Run("quit", "Quit"))
            .unwrap();
        app.open_menu(0);
        let area = ui::menu_box(screen, 0, &super::menu_titles(), 0, &super::menu_rows(0));
        frame.menu = Some(area);
        let quit = dispatch_mouse(
            &mut app,
            mouse_at(press, area.x + 1, area.y + 1 + quit_row as u16),
            &frame,
        );
        assert!(quit);
        // And a menu item that quits nothing says so.
        let (mut app, path3) = open_one("menu-quit-3", "# A\n");
        app.config.menu = true;
        app.open_menu(0);
        assert!(!dispatch_mouse(
            &mut app,
            mouse_at(press, area.x + 1, area.y + 1),
            &frame
        ));
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(path2);
        let _ = std::fs::remove_file(path3);
    }

    #[test]
    fn closing_a_window_never_drops_unsaved_edits_without_asking() {
        // Found reading close_active after the fuzz emptied the views: the
        // last window closed without the quit prompt, and the only window
        // on a modified buffer took the edits with it.
        let (mut app, path) = open_one("close-unsaved", "# A\n");
        app.set_mode(Mode::Edit);
        keys(&mut app, "edit");
        assert!(app.active_buffer().modified);
        assert!(
            !ctrl(&mut app, 'w'),
            "the last window with edits: not a quit"
        );
        assert!(
            app.confirm_quit,
            "but the quit prompt, as Ctrl-Q would give"
        );
        assert_eq!(app.views.len(), 1);
        app.confirm_quit = false;

        // A second window on another file; closing the edited file's only
        // window is refused with a message, and the window stays.
        let other = temp_markdown("close-unsaved-other", "# B\n");
        let width = app.views[0].pane_width();
        app.open_path(&other, width).expect("open other");
        assert_eq!(app.views.len(), 2);
        app.active = 0;
        assert!(!ctrl(&mut app, 'w'));
        assert_eq!(app.views.len(), 2, "the window stays");
        assert!(
            app.status_message
                .as_deref()
                .unwrap_or("")
                .contains("unsaved")
        );
        // Two windows on the edited file: one can go.
        app.split(SplitMode::Split(Direction::SideBySide));
        assert_eq!(app.views.len(), 3);
        assert!(!ctrl(&mut app, 'w'));
        assert_eq!(app.views.len(), 2);
        assert_eq!(app.buffers.len(), 2, "the buffer and its edits are kept");
        // A clean last window closes and that is a quit.
        let (mut app, path3) = open_one("close-clean", "# A\n");
        assert!(ctrl(&mut app, 'w'));
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(other);
        let _ = std::fs::remove_file(path3);
    }
}

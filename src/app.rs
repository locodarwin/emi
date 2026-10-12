//! The application shell: argument handling, the multi-buffer workspace, and
//! the event loop that owns the terminal.
//!
//! A [`Buffer`] is a file plus its parsed render and diagnostics. A [`View`] is
//! a pane onto one buffer with its own scroll, wrap, collapse and search state.
//! Milestone 3 opens one view per buffer (tabs); the window tree that adds
//! splits sits on top of the same view state.

use std::io;
use std::path::{Path, PathBuf};

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyModifiers, MouseButton,
    MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;

use crate::command::{Command, Outcome};
use crate::core::clipboard;
use crate::core::config;
use crate::core::config::{Config, Keymap, Session, SessionView, SessionWindow, ThemeName};
use crate::core::diag::{self, Diagnostic};
use crate::core::edit::{self, Cursor, History};
use crate::core::export;
use crate::core::files::{self, Entry};
use crate::core::images::{self, ImageStore};
use crate::core::layout::{ImagePlan, Layout};
use crate::core::links::{self, Resolution};
use crate::core::md;
use crate::core::model::{LinkEntry, RenderedDoc, Role};
use crate::core::render_out;
use crate::core::replace::{self, Occurrence};
use crate::core::search::{Pattern, SearchMatch};
use crate::core::spell::Spell;
use crate::core::stats::{self, ReadingStats};
use crate::ui::kitty::{self, Placed};
use crate::ui::{
    self, EditStatus, Theme, ansi_document, detect_depth, paint, paint_border, paint_browser,
    paint_cursor, paint_diagnostics, paint_list_overlay, paint_outline, paint_picker, paint_prompt,
    paint_selection, paint_stats, paint_status, paint_status_edit, paint_tabs,
};
use crate::window::{Axis, Direction, Grow, Window};

/// What the program should do, derived from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgsAction {
    Version,
    Usage,
    /// No paths given: restore the saved session instead of showing usage.
    Restore,
    /// `keymap` is `Some` only when `--keymap` was actually passed. `None`
    /// means "not on the command line", which is what lets the environment
    /// and the config file have their say; folding those in here would make
    /// the precedence unobservable and untestable.
    Open {
        paths: Vec<PathBuf>,
        keymap: Option<Keymap>,
        theme: Option<ThemeName>,
    },
}

pub fn resolve_args(args: &[String]) -> ArgsAction {
    // No arguments at all means "pick up where I left off".
    if args.is_empty() {
        return ArgsAction::Restore;
    }
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut keymap: Option<Keymap> = None;
    let mut theme: Option<ThemeName> = None;
    let mut index = 0usize;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--version" || arg == "-V" {
            return ArgsAction::Version;
        }
        if let Some(value) = arg.strip_prefix("--keymap=") {
            match Keymap::parse(value) {
                Some(parsed) => keymap = Some(parsed),
                None => return ArgsAction::Usage,
            }
        } else if let Some(value) = arg.strip_prefix("--theme=") {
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
        } else if arg == "--keymap" || arg == "-k" {
            // The value is the next argument, if there is one.
            match args.get(index + 1).and_then(|value| Keymap::parse(value)) {
                Some(parsed) => {
                    keymap = Some(parsed);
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
        return ArgsAction::Usage;
    }
    ArgsAction::Open {
        paths,
        keymap,
        theme,
    }
}

pub fn usage() -> &'static str {
    "\
emi - read and write markdown in the terminal

Usage: emi [--keymap vim|modeless] [file.md ...]

With no file, emi reopens the session saved by `:save-session` - the same
files, windows and cursors - and prints this when there is none to reopen.

Options:
  -V, --version           print the version
  -k, --keymap <name>     keymap: vim (default) or modeless
      --theme <name>      default, light or minimal
  Both default to $XDG_CONFIG_HOME/emi/config.toml, falling back to
  ~/.config/emi/config.toml, and a flag overrides the file.
  EMI_KEYMAP overrides the keymap the same way.

Commands (type `:` then the name, or F1 / Ctrl-Shift-P for the palette,
which lists every command with its key):
  w / wall                 write this file / every changed file
  q / q!                   quit (asking about changes) / quit regardless
  copy plain|ansi|source   copy the rendered view, or the raw source
  export-html / export-pdf standalone HTML, or a PDF through a converter
  theme-default / theme-light / theme-minimal   switch theme for this run
  keymap-vim / keymap-modeless  switch keymap for this run
  save-session             remember these files, windows and cursors
  clear-session            forget the saved session

Keys (reading mode):
  j/k, arrows, PgUp/PgDn, Home/End  scroll (vim keymap: gg / G too)
  h/l                            pan horizontally (code, tables)
  Tab / Shift-Tab                next / previous tab
  1-9                            select tab
  Ctrl-W s/v                     split below / to the right
  Ctrl-W w/p                     focus next / previous window
  Ctrl-W q                       close the focused window
  Ctrl-W o                       keep only the focused window
  Ctrl-W + - < >                 resize the focused window
  Ctrl-W =                       equalize window sizes
  Ctrl-P                         fuzzy file picker
  Ctrl-B                         file browser
  Ctrl-F                         search every file under the root
  F1 / Ctrl-Shift-P              command palette
  z                              toggle soft wrap
  o                              toggle the outline panel
  [  ]                           previous / next heading
  /                              search in this file
  R                              replace across open files
  L                              follow a link
  F                              footnote: reference to definition and back
  M                              reveal the next image's path
  f                              collapse / expand frontmatter
  S                              reading stats
  D                              problems (diagnostics)
  Space                          tick the first task checkbox in view (saves)
  q/Esc                          quit

Keys (vim keymap, editor):
  i/a/I/A/o/O                   enter insert mode
  v/V                           visual / visual line
  h j k l, 0, $, w b e, gg G    motions
  d + motion, dd, c + motion, cc delete or change
  x                             delete the character
  y + motion, yy                yank; p / P paste after / before
  u / Ctrl-R                    undo / redo
  Esc                           back to normal mode

Keys (modeless keymap, editor):
  e or F2                        enter / leave the editor
  arrows, Home/End, PgUp/PgDn    move the cursor
  typing, Enter, Backspace       edit the source
  Ctrl-U / Ctrl-R                undo / redo
  Ctrl-C / Ctrl-V                copy the line or selection / paste
  Esc                            back to reading
"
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

/// The file browser overlay: the directory on screen, its entries, and the
/// cursor.
#[derive(Debug, Clone)]
pub struct FileBrowserState {
    pub dir: PathBuf,
    pub entries: Vec<Entry>,
    pub selection: usize,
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

/// The command palette: what has been typed, the commands it matches, and
/// which one is selected.
///
/// The rows are the *filtered* command table, recomputed on every keystroke
/// rather than stored twice - the table is small enough that keeping a copy
/// in sync would be more code than recomputing it.
#[derive(Debug, Clone, Default)]
pub struct PaletteState {
    pub query: String,
    /// Indices into [`Command::table`], best match first.
    pub matches: Vec<usize>,
    pub selection: usize,
}

impl PaletteState {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            matches: (0..Command::table().len()).collect(),
            selection: 0,
        }
    }
}

/// A key sequence in progress in the vim keymap: an optional repeat count, an
/// optional pending operator, and an optional pending prefix (`g` of `gg`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Pending {
    pub count: usize,
    pub operator: Option<char>,
    pub prefix: Option<char>,
}

impl Pending {
    /// The count to act with; no digits typed means one.
    pub fn count(&self) -> usize {
        self.count.max(1)
    }

    /// True when nothing is half-typed.
    pub fn is_empty(&self) -> bool {
        self.count == 0 && self.operator.is_none() && self.prefix.is_none()
    }
}

/// Which pane a view is showing and, over the source, which mode it is in.
///
/// `Reading` is the rendered document the first three milestones built. The
/// other three are editor modes over the raw source, and are what the vim
/// keymap's normal/insert/visual move between. They are kept distinct because
/// "the reader" and "normal mode over the source" are different places to be:
/// normal mode edits, the reader does not.
///
/// The mode is per view, not per buffer: a buffer open in two windows gives
/// each window its own cursor and mode, the way panes in a normal editor do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// The rendered markdown document.
    #[default]
    Reading,
    /// Navigating and editing the raw source without typing into it.
    Normal,
    /// Typing into the raw source.
    Insert,
    /// Selecting a run of source characters.
    Visual,
}

impl Mode {
    /// The name shown in the editor status line.
    pub fn label(self) -> &'static str {
        match self {
            Mode::Reading => "READ",
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
        }
    }

    /// Whether this mode shows the source editor rather than the render.
    pub fn is_edit(self) -> bool {
        !matches!(self, Mode::Reading)
    }
}

/// A file loaded into the workspace: its path, canonical identity, raw text,
/// parsed render and diagnostics. Viewing state lives on [`View`].
pub struct Buffer {
    pub path: PathBuf,
    /// Canonical path used to detect that a file is already open.
    pub key: PathBuf,
    pub text: String,
    pub doc: RenderedDoc,
    pub diagnostics: Vec<Diagnostic>,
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
    /// Set by an edit: `doc`, `diagnostics` and every reader layout on this
    /// buffer describe an older `text`. Cleared by `App::freshen`, which is
    /// called when something is about to read them.
    ///
    /// The editor paints the source, so while a file is being typed into,
    /// nothing on screen needs the rendered document - and rendering it on
    /// every keystroke cost 52ms a character on a 48,000-line file. The
    /// document is rebuilt when a reader view, an overlay or a copy is about
    /// to look at it, which for a file with one window on it is when `Esc`
    /// returns to the reader.
    pub stale: bool,
}

/// The embed context for one file in one tree.
fn embeds_for(path: &Path, root: &Path) -> md::Embeds {
    md::Embeds {
        current: path.to_path_buf(),
        root: root.to_path_buf(),
    }
}

impl Buffer {
    /// Open `path` with the tree root an embed's bare name is searched in.
    ///
    /// The root is stored rather than passed in again at every re-render,
    /// because a reload has to resolve embeds the same way the first render
    /// did or the page would change for a reason the file does not explain.
    pub fn open_in(path: &Path, root: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        let doc = md::render_in(&text, Some(embeds_for(path, root)));
        let diagnostics = diag::scan(&text);
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        Ok(Self {
            path: path.to_path_buf(),
            root: root.to_path_buf(),
            key,
            stale: false,
            saved: text.clone(),
            text,
            doc,
            diagnostics,
            modified: false,
            history: History::new(),
        })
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
        self.diagnostics = diag::scan(&text);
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
/// width; [`View::source_layout`] is the raw source laid out the same way, for
/// the editor.
pub struct View {
    pub buffer: usize,
    pub scroll: usize,
    pub x_scroll: usize,
    pub wrap: bool,
    pub frontmatter_collapsed: bool,
    pub search: SearchState,
    pub layout: Layout,
    /// The buffer's source lines, one display row each, for edit mode. Kept
    /// alongside the rendered layout so toggling does not re-render.
    pub source_layout: Layout,
    /// Columns a tab is drawn across in the source view. Display only; the
    /// buffer's characters and every cursor position are unaffected.
    pub tab_width: usize,
    /// Editing mode of this view. `Normal` is the rendered reader.
    pub mode: Mode,
    /// The editing cursor: a 0-based line and char column in the source.
    pub cursor: Cursor,
    /// The column vertical motion is aiming for, so moving down a short line
    /// and back up returns to where the cursor started.
    pub goal_col: usize,
    /// The anchor of a visual-mode selection.
    pub anchor: Option<Cursor>,
    /// Whether the current selection is whole lines (vim's `V`) rather than
    /// characters.
    pub visual_linewise: bool,
    /// A half-typed vim key sequence, waiting for its second key.
    pub pending: Pending,
    layout_width: usize,
    /// Whether `layout` was built with an image plan. A view is born
    /// without one, because the terminal's cell size is not known until the
    /// first frame, and is rebuilt once it is.
    images_planned: bool,
}

impl View {
    fn new(buffer: usize, doc: &RenderedDoc, source: &str, width: usize, tab_width: usize) -> Self {
        let width = width.max(1);
        Self {
            buffer,
            scroll: 0,
            x_scroll: 0,
            wrap: true,
            frontmatter_collapsed: false,
            search: SearchState::default(),
            layout: Layout::build(doc, width, true, false, tab_width),
            // Built from the buffer's own text, so a view never holds a
            // source layout that disagrees with the file it shows.
            source_layout: Layout::build(
                &edit::source_doc(source, tab_width),
                width,
                false,
                false,
                tab_width,
            ),
            tab_width,
            mode: Mode::Reading,
            cursor: Cursor::default(),
            goal_col: 0,
            anchor: None,
            visual_linewise: false,
            pending: Pending::default(),
            layout_width: width,
            images_planned: false,
        }
    }

    /// Rebuild the layout for a new content width, if it changed.
    ///
    /// `source` is the buffer's raw text, taken verbatim: the editor must show
    /// and edit exactly the bytes on disk. It deliberately does not come from
    /// `doc.source_lines`, which strips `\r` and drops a trailing empty line,
    /// so a round-trip through it would rewrite CRLF files and eat the final
    /// newline.
    fn relayout(
        &mut self,
        doc: &RenderedDoc,
        source: &str,
        width: usize,
        plan: Option<&ImagePlan>,
    ) {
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
        self.source_layout = Layout::build(
            &edit::source_doc(source, self.tab_width),
            width,
            false,
            false,
            self.tab_width,
        );
    }

    /// Drop the cached layout so the next relayout rebuilds at the new width.
    fn invalidate_layout(&mut self) {
        self.layout_width = 0;
    }

    /// The content width this view's layout was last built for.
    pub fn layout_width(&self) -> usize {
        self.layout_width
    }

    /// The layout this view paints: the rendered document while reading, the
    /// raw source while editing.
    ///
    /// A method rather than a condition inside the draw closure because the
    /// closure is not reachable from a test, and the condition there was
    /// wrong for a whole milestone: `mode != Mode::Normal` is true in
    /// `Reading` too, so the reader painted source and the editor painted the
    /// render. `pane_layout_is_the_render_while_reading` covers it now.
    pub fn pane_layout(&self) -> &Layout {
        if self.mode.is_edit() {
            &self.source_layout
        } else {
            &self.layout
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
    /// Tree root for the browser and picker: the directory of the first file.
    pub root: PathBuf,
    pub browser: Option<FileBrowserState>,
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
    /// A pending quit confirmation: the buffers with unsaved edits are named
    /// in `quit_names`, and `quit_save_all` records whether the answer was
    /// "write and leave" rather than "leave anyway".
    pub confirm_quit: bool,
    pub quit_names: Vec<String>,
    pub quit_save_all: bool,
    /// Transient feedback shown in the focused window until the next key.
    pub status_message: Option<String>,
    pub outline_open: bool,
    pub outline_selection: usize,
    /// The border being dragged, as an index into the window tree's border
    /// list. Held across events because the pointer leaves the border's own
    /// column the moment it starts moving it.
    pub drag_border: Option<usize>,
    /// Which image `M` reveals next. Walking the list needs somewhere to
    /// keep its place: deriving it from the scroll position stalls on an
    /// image near the end of a document, where the pane cannot scroll far
    /// enough to put the placeholder at the top.
    pub image_reveal: usize,
    pub stats_open: bool,
    pub stats: ReadingStats,
    pub diag_open: bool,
    pub diag_selection: usize,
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
    /// The command palette: the query and the filtered rows.
    pub palette: Option<PaletteState>,
    /// Which keymap the session responds to.
    /// The user's settings, loaded once at startup.
    pub config: Config,
    /// The resolved theme. Built once, at the terminal's color depth, so
    /// no style call has to reduce a color while painting.
    pub theme: Theme,
    /// The spellchecker, its answers so far, and the user's own words.
    pub spell: Spell,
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
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))),
        };
        let buffer = Buffer::open_in(path, &root)?;
        let view = View::new(0, &buffer.doc, &buffer.text, 80, config.tab_width);
        Ok(Self {
            buffers: vec![buffer],
            views: vec![view],
            active: 0,
            tree: Window::new(0),
            want_window_cmd: false,
            root,
            browser: None,
            picker: None,
            file_search: None,
            replace: None,
            confirm_replace: false,
            links_open: false,
            link_selection: 0,
            confirm_create: None,
            status_message: None,
            confirm_quit: false,
            quit_names: Vec::new(),
            quit_save_all: false,
            outline_open: false,
            outline_selection: 0,
            drag_border: None,
            image_reveal: 0,
            stats_open: false,
            stats: ReadingStats {
                words: 0,
                chars: 0,
                lines: 0,
                read_minutes: 0,
            },
            diag_open: false,
            diag_selection: 0,
            command: None,
            command_text: String::new(),
            clipboard: None,
            clipboard_linewise: false,
            view_height: 20,
            screen_width: 80,
            screen_height: 24,
            palette: None,
            theme: Theme::new(config.theme, detect_depth()),
            spell: Spell::new(
                config.spell,
                config.spell_command.as_deref(),
                config::words_path(),
            ),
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
        })
        .map(|mut app| {
            // `wrap` is the default for newly opened views; `z` still toggles
            // any individual view afterwards.
            if !app.config.wrap {
                app.views[0].wrap = false;
                app.views[0].invalidate_layout();
            }
            app.rebuild_diagnostics();
            app
        })
    }

    /// Open several files from the command line. The first must open; a later
    /// file that fails to read is skipped rather than aborting the session.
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
            let _ = app.open_path(path, 80);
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
        if let Some(view_index) = self.view_showing(path) {
            self.select_view(view_index);
            return Ok(self.views[view_index].buffer);
        }
        let buffer_index = self.find_or_open_buffer(path)?;
        let view_index = self.views.len();
        let tab_width = self.config.tab_width;
        let mut view = View::new(
            buffer_index,
            &self.buffers[buffer_index].doc,
            &self.buffers[buffer_index].text,
            width,
            tab_width,
        );
        // A view opened later gets the same wrap default as the first one.
        if !self.config.wrap {
            view.wrap = false;
        }
        self.views.push(view);
        self.tree.retarget_leaf(self.active, view_index);
        self.active = view_index;
        Ok(buffer_index)
    }

    /// Open `path` in a fresh pane split off the focused window, then focus
    /// that pane. Used by "follow in a split"; the "same view" case is
    /// [`App::open_path`].
    fn open_path_split(&mut self, path: &Path, direction: Direction) {
        if let Some(view_index) = self.view_showing(path) {
            self.select_view(view_index);
            return;
        }
        let Ok(buffer_index) = self.find_or_open_buffer(path) else {
            return;
        };
        let width = self.views[self.active].layout_width().max(1);
        let view_index = self.views.len();
        let tab_width = self.config.tab_width;
        let mut view = View::new(
            buffer_index,
            &self.buffers[buffer_index].doc,
            &self.buffers[buffer_index].text,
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
    }

    /// The view already showing `path`, if any.
    fn view_showing(&self, path: &Path) -> Option<usize> {
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.views
            .iter()
            .position(|view| self.buffers[view.buffer].key == key)
    }

    /// The buffer for `path`, reading it in if it is not open yet.
    fn find_or_open_buffer(&mut self, path: &Path) -> Result<usize, String> {
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(buffer_index) = self.buffers.iter().position(|buffer| buffer.key == key) {
            return Ok(buffer_index);
        }
        let buffer = Buffer::open_in(path, &self.root)?;
        self.buffers.push(buffer);
        self.rebuild_diagnostics();
        Ok(self.buffers.len() - 1)
    }

    /// Close the active view (and its window, if it has one). Returns `true`
    /// when that was the last view, so the caller should quit.
    pub fn close_active(&mut self) -> bool {
        if self.views.is_empty() {
            return true;
        }
        let removed = self.active;
        let removed_buffer = self.views[removed].buffer;
        let tree_empty = self.tree.remove_leaf(removed);
        self.views.remove(removed);
        self.tree.shift_down(removed);
        if !self.views.iter().any(|view| view.buffer == removed_buffer) {
            self.buffers.remove(removed_buffer);
            for view in &mut self.views {
                if view.buffer > removed_buffer {
                    view.buffer -= 1;
                }
            }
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
        let width = self.views[active].layout_width();
        let view_index = self.views.len();
        let tab_width = self.config.tab_width;
        let mut view = View::new(
            buffer_index,
            &self.buffers[buffer_index].doc,
            &self.buffers[buffer_index].text,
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

    /// Move focus to the next (`dir = 1`) or previous (`dir = -1`) visible
    /// window in tree order.
    pub fn focus_window(&mut self, dir: i32) {
        let mut leaves = Vec::new();
        self.tree.leaves(&mut leaves);
        if leaves.len() < 2 {
            return;
        }
        let Some(position) = leaves.iter().position(|view| *view == self.active) else {
            return;
        };
        let next = (position as i32 + dir).rem_euclid(leaves.len() as i32) as usize;
        self.active = leaves[next];
    }

    /// Close every window except the focused one, dropping the other views.
    pub fn keep_only(&mut self) {
        if self.views.len() <= 1 {
            return;
        }
        let kept = self.views.remove(self.active);
        self.views.clear();
        self.views.push(kept);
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

    /// Grow or shrink the focused window along `axis`.
    fn resize_window(&mut self, axis: Axis, grow: Grow) {
        self.tree.adjust(self.active, axis, grow);
    }

    pub fn equalize(&mut self) {
        self.tree.equalize();
    }

    /// Rebuild a view's layout for a new content width, if it changed.
    fn relayout_view(&mut self, index: usize, width: usize) {
        let width = width.max(1);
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
        let source = self.buffers[buffer_index].text.clone();
        self.views[index].relayout(
            &self.buffers[buffer_index].doc,
            &source,
            width,
            plan.as_ref(),
        );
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
        }
    }

    /// Every picture on screen this frame: each reader view's reservations
    /// that the scroll leaves in view, cropped to what shows, and none
    /// under an overlay or on the row a prompt is using.
    pub fn image_placements(&self, leaves: &[(usize, Rect)]) -> Vec<Placed> {
        let mut out = Vec::new();
        for &(view_index, area) in leaves {
            let view = &self.views[view_index];
            if view.mode.is_edit() || view.layout.images.is_empty() {
                continue;
            }
            let is_active = view_index == self.active;
            if is_active && self.overlay_covers() {
                continue;
            }
            let prompt = is_active
                && (view.search.open
                    || self.command.is_some()
                    || self.status_message.is_some()
                    || self.confirm_create.is_some()
                    || self.confirm_quit
                    || self.confirm_replace);
            let content_h = (area.height as usize).saturating_sub(1);
            let visible = content_h.saturating_sub(usize::from(prompt));
            if visible == 0 {
                continue;
            }
            let buffer = &self.buffers[view.buffer];
            for placement in &view.layout.images {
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
        self.palette.is_some()
            || self.picker.is_some()
            || self.browser.is_some()
            || self.file_search.is_some()
            || self.replace.is_some()
            || self.links_open
            || self.stats_open
            || self.diag_open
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
            .layout
            .rows
            .len()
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
        if view.mode.is_edit() {
            return self.click_in_editor(view_index, area, column, offset);
        }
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

    /// Put the cursor where the editor was clicked.
    ///
    /// Source rows are one per line, so the display row is the line. The
    /// column is translated through `char_at_column`, the inverse of the
    /// `display_column` the caret is painted with, so clicking either half
    /// of a wide character or anywhere inside a tab lands on that character.
    ///
    /// The window clicked is already focused by the time this runs, which is
    /// what makes `set_cursor` - which moves the focused view's cursor - the
    /// right thing to call with a view index in hand.
    fn click_in_editor(&mut self, view_index: usize, area: Rect, column: u16, offset: u16) -> bool {
        let view = &self.views[view_index];
        let line = view.scroll + offset as usize;
        if line >= edit::line_count(&self.buffers[view.buffer].text) {
            return false;
        }
        // Every editor row is fixed, so the pan always applies.
        let within = (column.saturating_sub(area.x)) as usize + view.x_scroll;
        let tab_width = view.tab_width;
        let text = &self.buffers[view.buffer].text;
        let col = edit::char_at_column(edit::line_at(text, line), within, tab_width);
        self.set_cursor(Cursor::new(line, col));
        true
    }

    /// Whether anything is covering the document: an overlay, a panel, a
    /// prompt or a confirmation.
    ///
    /// Mirrors the chain in `dispatch`, which decides the same thing for
    /// keys. The in-file search bar is not among them: it is one row and the
    /// document is still there to be read and scrolled.
    fn overlay_open(&self) -> bool {
        self.palette.is_some()
            || self.picker.is_some()
            || self.browser.is_some()
            || self.file_search.is_some()
            || self.replace.is_some()
            || self.links_open
            || self.stats_open
            || self.diag_open
            || self.outline_open
            || self.command.is_some()
            || self.confirm_quit
            || self.confirm_replace
            || self.confirm_create.is_some()
    }

    fn clamp_view_scroll(&mut self, index: usize, view_height: usize) {
        let max = self.views[index]
            .layout
            .rows
            .len()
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
        let view = self.active_view_mut();
        view.search.open = true;
        view.search.query.clear();
        view.search.pattern = None;
        view.search.matches.clear();
        view.search.cursor = 0;
    }

    fn refresh_search(&mut self) {
        let buffer_index = self.views[self.active].buffer;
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

    pub fn open_diagnostics(&mut self) {
        self.diag_open = true;
        self.diag_selection = 0;
    }

    fn jump_to_diagnostic(&mut self) {
        let buffer_index = self.views[self.active].buffer;
        let line = self.buffers[buffer_index]
            .diagnostics
            .get(self.diag_selection)
            .map(|diag| diag.line);
        if let Some(line) = line {
            self.diag_open = false;
            if let Some(display) = self.views[self.active]
                .layout
                .display_row_for_source_line(line)
            {
                self.views[self.active].scroll = display;
            }
        }
    }

    // -- file browser -------------------------------------------------------

    pub fn open_browser(&mut self) {
        // `Path::new("README.md").parent()` is `Some("")`, not `None`, so a
        // file opened by a bare name gave the browser an empty directory to
        // list and it painted nothing at all. The tree root is what a file
        // with no directory of its own belongs to.
        let dir = self
            .active_buffer()
            .path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.root.clone());
        self.browser = Some(FileBrowserState {
            entries: files::dir_entries(&dir),
            dir,
            selection: 0,
        });
    }

    /// Enter in the browser: descend into a directory or open a file.
    fn browser_activate(&mut self) {
        let Some(browser) = &self.browser else {
            return;
        };
        let Some(entry) = browser.entries.get(browser.selection) else {
            return;
        };
        if entry.is_dir {
            let dir = entry.path.clone();
            self.browser = Some(FileBrowserState {
                entries: files::dir_entries(&dir),
                dir,
                selection: 0,
            });
        } else {
            let path = entry.path.clone();
            let width = self.views[self.active].layout_width();
            self.browser = None;
            let _ = self.open_path(&path, width);
        }
    }

    /// Move to the parent directory, keeping the directory we came from
    /// selected.
    fn browser_up(&mut self) {
        let Some(browser) = &self.browser else {
            return;
        };
        let current = browser.dir.clone();
        let Some(parent) = current.parent().map(Path::to_path_buf) else {
            return;
        };
        let entries = files::dir_entries(&parent);
        let selection = entries
            .iter()
            .position(|entry| entry.path == current)
            .unwrap_or(0);
        self.browser = Some(FileBrowserState {
            dir: parent,
            entries,
            selection,
        });
    }

    fn browser_move(&mut self, delta: i32) {
        if let Some(browser) = &mut self.browser
            && !browser.entries.is_empty()
        {
            let len = browser.entries.len() as i32;
            browser.selection = (browser.selection as i32 + delta).rem_euclid(len) as usize;
        }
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
        let width = self.views[self.active].layout_width();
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
        let width = self.views[self.active].layout_width();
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
        self.rebuild_diagnostics();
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

    /// Recompute every buffer's diagnostics: the structural scan plus broken
    /// internal links resolved against the current tree.
    fn rebuild_diagnostics(&mut self) {
        // The links come from the rendered document, so a stale buffer's
        // would be an older text's.
        for index in 0..self.buffers.len() {
            self.freshen(index);
        }
        let root = self.root.clone();
        let spell = &mut self.spell;
        for buffer in &mut self.buffers {
            buffer.diagnostics =
                diag::for_buffer(&buffer.text, &buffer.path, &root, &buffer.doc.links);
            attach_spelling(spell, buffer);
        }
    }

    /// Add the selected diagnostic's misspelled word to the word list, and
    /// drop every problem it caused.
    pub fn add_word_from_diagnostic(&mut self) {
        let word = self
            .active_buffer()
            .diagnostics
            .get(self.diag_selection)
            .and_then(|diagnostic| diagnostic.word.clone());
        let Some(word) = word else {
            self.status_message = Some("not a spelling problem".to_string());
            return;
        };
        match self.spell.add_word(&word) {
            Ok(()) => {
                self.rebuild_diagnostics();
                let len = self.active_buffer().diagnostics.len();
                self.diag_selection = self.diag_selection.min(len.saturating_sub(1));
                let path = self
                    .spell
                    .words_path
                    .as_deref()
                    .map(file_name)
                    .unwrap_or_else(|| "words".to_string());
                self.status_message = Some(format!("added {word} to {path}"));
            }
            Err(err) => self.status_message = Some(err),
        }
    }

    // -- editing ----------------------------------------------------------------

    /// Forget a half-typed vim key sequence.
    pub fn clear_pending(&mut self) {
        self.active_view_mut().pending = Pending::default();
    }

    /// Put the cursor somewhere, clamped, keeping the goal column in step.
    pub fn set_cursor(&mut self, cursor: Cursor) {
        let view = self.active_view_mut();
        view.cursor = cursor;
        view.goal_col = view.goal_col.max(view.cursor.col);
        self.clamp_cursor();
    }

    /// Enter visual mode with the anchor at the cursor. `linewise` (vim's `V`)
    /// is recorded so the selection covers whole lines.
    pub fn start_visual(&mut self, linewise: bool) {
        let view = self.active_view_mut();
        view.anchor = Some(view.cursor);
        view.visual_linewise = linewise;
        view.mode = Mode::Visual;
    }

    /// Drop the selection and return to normal mode.
    pub fn clear_selection(&mut self) {
        let view = self.active_view_mut();
        view.anchor = None;
        view.visual_linewise = false;
        if view.mode == Mode::Visual {
            view.mode = Mode::Normal;
        }
    }

    /// The selected span, ordered, or `None` when nothing is selected.
    pub fn selection_range(&self) -> Option<edit::Range> {
        self.selection_range_for(self.active)
    }

    /// The selected span in view `index`, ordered, or `None` when nothing is
    /// selected.
    pub fn selection_range_for(&self, index: usize) -> Option<edit::Range> {
        let view = &self.views[index];
        let anchor = view.anchor?;
        let text = &self.buffers[view.buffer].text;
        if view.visual_linewise {
            let (from, to) = ordered(anchor, view.cursor);
            // A linewise selection takes the lines whole, so it runs from the
            // start of the first through the start of the line after the last.
            return Some(edit::Range::between(
                text,
                Cursor::new(from.line, 0),
                Cursor::new(to.line + 1, 0),
                false,
            ));
        }
        // A characterwise selection is inclusive of both ends, as in vim, so
        // selecting one character yields a one-character range.
        let (from, to) = ordered(anchor, view.cursor);
        Some(edit::Range::between(text, from, to, true))
    }

    /// The selection in view `index` as two source cursors, for the painter.
    /// `None` when nothing is selected.
    pub fn selection_cursors_for(&self, index: usize) -> Option<(Cursor, Cursor)> {
        let view = &self.views[index];
        if view.mode != Mode::Visual {
            return None;
        }
        let range = self.selection_range_for(index)?;
        if range.is_empty() {
            return None;
        }
        let text = &self.buffers[view.buffer].text;
        Some((
            Cursor::from_byte(text, range.from),
            Cursor::from_byte(text, range.to.saturating_sub(1)),
        ))
    }

    /// `o` and `O`: open a blank line below or above the cursor's and edit it.
    pub fn open_line(&mut self, below: bool) {
        let cursor = self.active_view().cursor;
        let at = if below {
            Cursor::new(cursor.line + 1, 0)
        } else {
            Cursor::new(cursor.line, 0)
        };
        self.apply_edit(|text, _| edit::insert_text(text, at, "\n"));
        self.set_cursor(at);
        self.set_mode(Mode::Insert);
    }

    /// Move the focused view into `mode`. Both layouts already exist, so the
    /// toggle itself touches nothing; only the painter's choice changes.
    ///
    /// Leaving the source for the reader keeps the cursor where it was, so
    /// dropping back into the editor returns to the same spot. Going the other
    /// way, from the reader into the editor, drops the cursor on the source
    /// line the reader has at the top of its viewport, so typing continues from
    /// where the reader was looking instead of jumping to the first line.
    pub fn set_mode(&mut self, mode: Mode) {
        let was_reading = self.active_view().mode == Mode::Reading;
        if was_reading && mode.is_edit() {
            let view = self.active_view();
            let line = view
                .layout
                .rows
                .get(view.scroll)
                .map_or(0, |row| row.source_line.saturating_sub(1));
            let target = self.active_view_mut();
            target.cursor = Cursor::new(line, 0);
            target.goal_col = 0;
            target.scroll = line;
            target.x_scroll = 0;
        }
        if mode == Mode::Reading {
            // The reader is about to paint the document this buffer's edits
            // have not been rendered into yet.
            let buffer_index = self.active_view().buffer;
            self.freshen(buffer_index);
        }
        self.active_view_mut().mode = mode;
        self.active_view_mut().anchor = None;
        self.clamp_cursor();
    }

    /// Flip between the rendered reader and the source editor. The editor side of
    /// the flip lands in insert mode, which is what a user asking to "edit"
    /// this file wants to type into.
    pub fn toggle_mode(&mut self) {
        let mode = self.active_view().mode;
        let next = if mode.is_edit() {
            Mode::Reading
        } else {
            Mode::Insert
        };
        self.set_mode(next);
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
        let at = self.active_view().cursor;
        self.apply_edit(|buffer, _| edit::insert_text(buffer, at, &text));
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

    /// Paste the text a yank put aside, after the cursor (`p`) or before it
    /// (`P`). Emi's own clipboard is tried before the system one so a yank
    /// inside emi pastes even on a terminal with no clipboard helper.
    ///
    /// A linewise yank pastes as a line: `p` starts a new line below and `P`
    /// one above, which is what makes `yy` then `p` duplicate a line instead
    /// of splicing the text into the middle of it.
    pub fn paste_after(&mut self, before: bool) {
        let linewise = self.clipboard_linewise;
        let text = match self.clipboard.clone() {
            Some(text) if !text.is_empty() => text,
            _ => match clipboard::read() {
                Some(text) => text,
                None => {
                    self.status_message = Some("no clipboard available".to_string());
                    return;
                }
            },
        };
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let source = self.buffers[buffer_index].text.clone();
        let cursor = self.views[index].cursor;
        let at = if linewise {
            Cursor::new(cursor.line + usize::from(!before), 0)
        } else if before {
            cursor
        } else {
            edit::move_right(&source, cursor)
        };
        self.apply_edit(|buffer, _| edit::insert_text(buffer, at, &text));
        self.status_message = Some("pasted".to_string());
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
        self.save_buffer(buffer_index);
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
                .map(|buffer| buffer.path.clone())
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
    pub fn session_path() -> Option<PathBuf> {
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
                self.status_message = Some(format!("session saved to {}", file_name(&path)));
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
                &buffer.text,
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
                &self.buffers[0].text,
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
        self.rebuild_diagnostics();
        missing
    }

    // -- the command palette --------------------------------------------------

    /// Open the palette with an empty query, showing every command.
    pub fn open_palette(&mut self) {
        self.palette = Some(PaletteState::new());
    }

    /// Re-filter the palette for its current query.
    fn refresh_palette(&mut self) {
        let Some(palette) = &mut self.palette else {
            return;
        };
        let table = Command::table();
        palette.matches = if palette.query.trim().is_empty() {
            (0..table.len()).collect()
        } else {
            // Match the name and the description, so "task" finds the command
            // whose *description* mentions a checkbox.
            let names: Vec<String> = table.iter().map(|spec| spec.name.to_string()).collect();
            let mut order = files::fuzzy_match(&palette.query, &names);
            let described: Vec<String> = table
                .iter()
                .map(|spec| format!("{} {}", spec.name, spec.description))
                .collect();
            let mut extra = files::fuzzy_match(&palette.query, &described);
            for index in extra.drain(..) {
                if !order.contains(&index) {
                    order.push(index);
                }
            }
            order
        };
        palette.selection = 0;
    }

    /// Move the palette selection.
    fn palette_move(&mut self, delta: i32) {
        let Some(palette) = &mut self.palette else {
            return;
        };
        if palette.matches.is_empty() {
            return;
        }
        let len = palette.matches.len() as i32;
        palette.selection = (palette.selection as i32 + delta).rem_euclid(len) as usize;
    }

    /// Close the palette, leaving the reader exactly as it was.
    pub fn close_palette(&mut self) {
        self.palette = None;
    }

    /// The command the palette has selected, if any.
    pub fn palette_command(&self) -> Option<Command> {
        let palette = self.palette.as_ref()?;
        palette
            .matches
            .get(palette.selection)
            .map(|index| Command::table()[*index].command)
    }

    // -- actions the command table performs ---------------------------------

    /// Ask to leave. `force` skips the unsaved-changes question entirely.
    ///
    /// The prompt is raised here rather than at the call site so that `q`,
    /// `:q` and the palette all get the same rule.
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

    /// Open the heading outline.
    pub fn open_outline(&mut self) {
        self.outline_open = true;
        self.outline_selection = 0;
    }

    /// Copy the cursor's line to the clipboard, as `yy` does.
    pub fn yank_line(&mut self) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let text = self.buffers[buffer_index].text.clone();
        let cursor = self.views[index].cursor;
        let range = edit::Range::between(
            &text,
            Cursor::new(cursor.line, 0),
            Cursor::new(cursor.line + 1, 0),
            false,
        );
        let copied = slice(text.as_str(), range);
        self.copy_text(&copied, "line");
        self.clipboard_linewise = true;
    }

    /// Switch theme for this session. The config file is not rewritten; the
    /// change is reported so the user can put it there if they want it kept.
    pub fn set_theme(&mut self, theme: ThemeName) {
        let depth = self.theme.depth();
        self.theme = Theme::new(theme, depth);
        self.config.theme = theme;
        self.status_message = Some(format!("theme: {}", theme.label()));
    }

    /// Switch keymap for this session, with the same rule as the theme.
    pub fn set_keymap(&mut self, keymap: Keymap) {
        self.config.keymap = keymap;
        self.status_message = Some(format!("keymap: {}", keymap.label()));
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

    /// Write `buffer_index` to its file.
    pub fn save_buffer(&mut self, buffer_index: usize) -> bool {
        let text = self.buffers[buffer_index].text.clone();
        let path = self.buffers[buffer_index].path.clone();
        if let Err(err) = std::fs::write(&path, &text) {
            self.status_message = Some(format!("cannot write {}: {err}", path.display()));
            return false;
        }
        self.buffers[buffer_index].saved = text;
        self.buffers[buffer_index].sync_modified();
        self.status_message = Some(format!("wrote {}", file_name(&path)));
        true
    }

    /// Write every buffer that holds unsaved edits. Used by the quit path,
    /// where losing a session's work is the worst outcome available.
    pub fn save_all_modified(&mut self) -> bool {
        let targets: Vec<usize> = self
            .buffers
            .iter()
            .enumerate()
            .filter(|(_, buffer)| buffer.modified)
            .map(|(index, _)| index)
            .collect();
        let mut all_ok = true;
        for index in targets {
            all_ok &= self.save_buffer(index);
        }
        all_ok
    }

    /// Whether any buffer in the workspace holds unsaved edits.
    pub fn any_modified(&self) -> bool {
        self.buffers.iter().any(|buffer| buffer.modified)
    }

    /// Whether the focused view is showing the source editor rather than the
    /// rendered document.
    pub fn is_editing(&self) -> bool {
        self.active_view().mode.is_edit()
    }

    /// Pull the focused view's cursor back inside its buffer and keep the goal
    /// column at least as far right as the cursor, so vertical motion after a
    /// clamp still aims where the user left off.
    pub fn clamp_cursor(&mut self) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let text = &self.buffers[buffer_index].text;
        let view = &mut self.views[index];
        view.cursor = view.cursor.clamp(text);
        view.goal_col = view.goal_col.max(view.cursor.col);
    }

    /// Re-render a buffer's document and diagnostics from its in-memory text,
    /// then hand the new source to every view onto it.
    ///
    /// This is the rule that keeps the reader honest: the rendered view is
    /// derived from the buffer, never re-read from disk, so what the editor
    /// shows and what the reader renders cannot drift apart.
    fn rederive_buffer(&mut self, buffer_index: usize) {
        // Everything downstream of the rendered document waits until it is
        // wanted. What cannot wait is the source layout, because that is
        // what the editor is painting right now.
        self.buffers[buffer_index].stale = true;
        let source = self.buffers[buffer_index].text.clone();
        for view in self
            .views
            .iter_mut()
            .filter(|view| view.buffer == buffer_index)
        {
            let width = view.layout_width.max(1);
            view.source_layout = Layout::build(
                &edit::source_doc(&source, view.tab_width),
                width,
                false,
                false,
                view.tab_width,
            );
        }
    }

    /// Bring a buffer's rendered document, diagnostics and reader layouts up
    /// to date with its text, if an edit has left them behind.
    fn freshen(&mut self, buffer_index: usize) {
        if !self.buffers[buffer_index].stale {
            return;
        }
        let root = self.root.clone();
        let path = self.buffers[buffer_index].path.clone();
        {
            let buffer = &mut self.buffers[buffer_index];
            buffer.doc = md::render_in(&buffer.text, Some(buffer.embeds()));
            buffer.diagnostics = diag::for_buffer(&buffer.text, &path, &root, &buffer.doc.links);
            attach_spelling(&mut self.spell, buffer);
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
        self.rederive_buffer(buffer_index);
        self.views[self.active].cursor = cursor_after;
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
        self.rederive_buffer(buffer_index);
        self.views[self.active].cursor = cursor_after;
        self.clamp_cursor();
    }

    /// Type one character at the cursor.
    pub fn insert_char(&mut self, ch: char) {
        let s = ch.to_string();
        self.apply_edit(|text, cursor| edit::insert_text(text, cursor, &s));
    }

    pub fn insert_newline(&mut self) {
        self.apply_edit(|text, cursor| edit::insert_text(text, cursor, "\n"));
    }

    pub fn insert_tab(&mut self) {
        self.apply_edit(|text, cursor| edit::insert_text(text, cursor, "\t"));
    }

    pub fn backspace(&mut self) {
        self.apply_edit(edit::backspace);
    }

    pub fn delete_forward(&mut self) {
        self.apply_edit(edit::delete_forward);
    }

    /// Cursor motions. Each clamps against the buffer and leaves the goal
    /// column alone, so moving down through a short line and back up returns
    /// to the column the cursor started in.
    pub fn move_cursor_left(&mut self) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let view = &mut self.views[index];
        let cursor = edit::move_left(&self.buffers[buffer_index].text, view.cursor);
        view.cursor = cursor;
        view.goal_col = view.goal_col.max(cursor.col);
    }

    pub fn move_cursor_right(&mut self) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let view = &mut self.views[index];
        let cursor = edit::move_right(&self.buffers[buffer_index].text, view.cursor);
        view.cursor = cursor;
        view.goal_col = view.goal_col.max(cursor.col);
    }

    pub fn move_cursor_vertical(&mut self, delta: i32) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let view = &mut self.views[index];
        let (cursor, goal) = edit::move_vertical(
            &self.buffers[buffer_index].text,
            view.cursor,
            view.goal_col,
            delta,
        );
        view.cursor = cursor;
        view.goal_col = goal;
    }

    pub fn move_cursor_line_start(&mut self) {
        let view = self.active_view_mut();
        view.cursor = edit::move_line_start(view.cursor);
        view.goal_col = 0;
    }

    pub fn move_cursor_line_end(&mut self) {
        let index = self.active;
        let buffer_index = self.views[index].buffer;
        let view = &mut self.views[index];
        view.cursor = edit::move_line_end(&self.buffers[buffer_index].text, view.cursor);
        view.goal_col = view.cursor.col;
    }

    /// Keep the focused view's cursor on screen: scroll to its line and pan
    /// horizontally when the column leaves the pane. Source rows are one per
    /// line, so the display row is the line number.
    pub fn ensure_cursor_visible(&mut self, view_height: usize, width: usize) {
        let view_height = view_height.max(1);
        let width = width.max(1);
        let index = self.active;
        let line = self.views[index].cursor.line;
        // Borrow the buffer text before the view mutably, not after.
        let line_text = edit::line_at(&self.buffers[self.views[index].buffer].text, line);
        let view = &mut self.views[index];
        let row = view.cursor.line;
        if row < view.scroll {
            view.scroll = row;
        } else if row >= view.scroll.saturating_add(view_height) {
            view.scroll = row + 1 - view_height;
        }
        // The caret is a character offset and cells are columns; a tab in
        // front of it is worth more than one cell.
        let col = edit::display_column(line_text, view.cursor.col, view.tab_width);
        if col < view.x_scroll {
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
            mode: view.mode.label(),
            line: cursor.line + 1,
            col: cursor.col + 1,
            total_lines: edit::line_count(text),
            line_width: edit::line_at(text, cursor.line).chars().count() + 1,
            modified: buffer.modified,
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
            Resolution::Missing(path) => {
                self.confirm_create = Some(PendingCreate { path, mode });
            }
        }
    }

    fn open_link(&mut self, path: &Path, mode: SplitMode) {
        match mode {
            SplitMode::SameView => {
                let width = self.views[self.active].layout_width();
                let _ = self.open_path(path, width);
            }
            SplitMode::Split(direction) => self.open_path_split(path, direction),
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
        match std::fs::write(&pending.path, "") {
            Ok(()) => {
                self.status_message = Some(format!("Created {}", file_name(&pending.path)));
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
    let _ = execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen);
    let _ = disable_raw_mode();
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

/// Height of the tab bar at the top of the screen. Each window draws its own
/// status line as its last row.
const TAB_HEIGHT: usize = 1;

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
        let width = size.width as usize;
        let height = size.height as usize;
        let body_height = height.saturating_sub(TAB_HEIGHT);
        let panel_w = if app.outline_open {
            (width / 4).clamp(12, 40)
        } else {
            0
        };
        // Windows live in the whole body; an open outline panel takes the left
        // edge of the screen and the window tree takes what is left.
        let tree_area = Rect::new(
            panel_w as u16,
            TAB_HEIGHT as u16,
            (width.saturating_sub(panel_w)).max(1) as u16,
            body_height as u16,
        );
        let (leaf_rects, border_rects) = app.tree.layout(tree_area);

        let active_view_index = app.active;
        // The cell size and the height decide how many rows a picture
        // takes, so they are read before the layouts that reserve them. Read
        // after, the first frame laid out without pictures and the second
        // one with, and a document opened on a picture showed it a key late.
        if app.kitty {
            app.update_cells(cell_size(), body_height);
        }
        // Render whatever this frame is about to read, before the layouts
        // that are built from it.
        app.freshen_for_frame();
        // Keep every visible window's layout and scroll valid at its size.
        for &(view_index, area) in &leaf_rects {
            app.relayout_view(view_index, area.width as usize);
            app.clamp_view_scroll(view_index, area.height.saturating_sub(1) as usize);
        }
        // In the editor the cursor must stay on screen; source rows are one per
        // line, so the display row is the line number.
        if app.is_editing()
            && let Some(&(_, area)) = leaf_rects
                .iter()
                .find(|(view, _)| *view == active_view_index)
        {
            app.ensure_cursor_visible(area.height.saturating_sub(1) as usize, area.width as usize);
        }
        let palette_rows: Vec<String> = app
            .palette
            .as_ref()
            .map(|palette| {
                palette
                    .matches
                    .iter()
                    .map(|index| {
                        let spec = &Command::table()[*index];
                        // The key hint is right-aligned in the painter, but
                        // keeping it in the text keeps one row per command.
                        let keys = if spec.keys.is_empty() {
                            String::new()
                        } else {
                            format!("   {}", spec.keys)
                        };
                        format!(":{:<16} {}{}", spec.name, spec.description, keys)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let palette_selection = app.palette.as_ref().map_or(0, |palette| palette.selection);
        let palette_query = app
            .palette
            .as_ref()
            .map(|palette| palette.query.clone())
            .unwrap_or_default();
        let edit_statuses: Vec<EditStatus> = (0..app.views.len())
            .map(|index| app.edit_status_for(index))
            .collect();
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
        let active_content_h = active_area.height.saturating_sub(1) as usize;
        // Recorded so the command table can page by a real height.
        app.view_height = active_content_h;
        app.screen_width = size.width;
        app.screen_height = size.height;
        let tab_names = app.tab_names();
        let spell_note = app.spell.label();
        let search_query: Option<Pattern> = {
            let view = app.active_view();
            if view.search.open {
                view.search.pattern.clone()
            } else {
                None
            }
        };
        // Picker and browser overlays are precomputed so the draw closure only
        // borrows them.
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
        let browser_dir = app.browser.as_ref().map(|browser| browser.dir.clone());
        let browser_selection = app.browser.as_ref().map_or(0, |browser| browser.selection);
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
        let browser_rows: Vec<(String, Role)> = app
            .browser
            .as_ref()
            .map(|browser| {
                browser
                    .entries
                    .iter()
                    .map(|entry| {
                        if entry.is_dir {
                            (format!("{}/", entry.name), Role::BrowserDir)
                        } else {
                            (entry.name.clone(), Role::BrowserFile)
                        }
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
        let confirm_text = app
            .confirm_create
            .as_ref()
            .map(|pending| format!("Create \"{}\"? (y/n)", pending.path.display()))
            .or_else(|| {
                app.confirm_quit.then(|| {
                    format!(
                        "{} unsaved: save all and quit (w), quit anyway (q), cancel (esc)?",
                        app.quit_names.join(", ")
                    )
                })
            })
            .or_else(|| {
                app.confirm_replace.then(|| {
                    format!(
                        "Replace {} occurrence(s) in {} file(s)? (y/n)",
                        app.replace_checked_count(),
                        app.replace_file_count()
                    )
                })
            });

        let views = &app.views;
        let buffers = &app.buffers;
        terminal.draw(|frame| {
            let tab_area = Rect::new(0, 0, size.width, TAB_HEIGHT as u16);
            paint_tabs(
                theme,
                tab_area,
                &tab_names,
                active,
                frame.buffer_mut(),
                None,
            );

            // Before the panes, so a pane that paints over its own edge
            // wins rather than leaving half a border behind. Nothing does
            // today, and the border is not content either way.
            for border in &border_rects {
                paint_border(theme, *border, frame.buffer_mut(), None);
            }

            if app.outline_open {
                let panel_area =
                    Rect::new(0, TAB_HEIGHT as u16, panel_w as u16, body_height as u16);
                let headings = &buffers[views[active].buffer].doc.headings;
                paint_outline(
                    theme,
                    panel_area,
                    headings,
                    app.outline_selection,
                    "Outline",
                    frame.buffer_mut(),
                    None,
                );
            }

            for &(view_index, area) in &leaf_rects {
                let view = &views[view_index];
                let buffer = &buffers[view.buffer];
                let content_h = area.height.saturating_sub(1);
                let content_area = Rect::new(area.x, area.y, area.width, content_h);
                // In the editor the pane shows the raw source instead of the
                // rendered document; both are ordinary layouts.
                let editing = view.mode.is_edit();
                let layout = view.pane_layout();
                paint(
                    layout,
                    theme,
                    content_area,
                    view.scroll,
                    view.x_scroll,
                    search_query.as_ref(),
                    frame.buffer_mut(),
                    None,
                );
                if editing {
                    let row = view.cursor.line.saturating_sub(view.scroll);
                    // The cursor is a character offset but cells are columns,
                    // so a line with tabs in front of it needs the two
                    // translated before the caret can be placed.
                    let line_text = edit::line_at(&buffer.text, view.cursor.line);
                    let column = edit::display_column(line_text, view.cursor.col, view.tab_width);
                    let col = column.saturating_sub(view.x_scroll);
                    if let Some((start, end)) = &selections[view_index] {
                        // Character offsets are not columns once a line
                        // holds a tab or a wide character, so the selection
                        // is translated the way the caret above is. It was
                        // landing beside the text it covered rather than on
                        // it.
                        let (from, to) =
                            edit::selection_columns(&buffer.text, *start, *end, view.tab_width);
                        paint_selection(
                            theme,
                            content_area,
                            from,
                            to,
                            view.scroll,
                            view.x_scroll,
                            frame.buffer_mut(),
                            None,
                        );
                    }
                    paint_cursor(theme, content_area, row, col, frame.buffer_mut(), None);
                }
                let status_area = Rect::new(area.x, area.y + content_h, area.width, 1);
                if editing {
                    let status = &edit_statuses[view_index];
                    paint_status_edit(
                        &buffer.path,
                        status,
                        view_index == active,
                        theme,
                        status_area,
                        frame.buffer_mut(),
                    );
                } else {
                    paint_status(
                        &buffer.path,
                        &view.layout,
                        view.scroll,
                        view.x_scroll,
                        view.wrap,
                        buffer.modified,
                        view_index == active,
                        theme,
                        status_area,
                        frame.buffer_mut(),
                    );
                }
            }

            // Overlays cover the focused window.
            let active_view = &views[active];
            let active_buffer = &buffers[active_view.buffer];
            if active_view.search.open {
                let prompt_area = Rect::new(
                    active_area.x,
                    active_area.y + active_content_h.saturating_sub(1) as u16,
                    active_area.width,
                    1,
                );
                let shown = search_line(&active_view.search);
                paint_prompt(theme, prompt_area, &shown, frame.buffer_mut(), None);
            } else if app.palette.is_some() {
                paint_picker(
                    theme,
                    active_area,
                    &palette_query,
                    "type a command…",
                    &palette_rows,
                    palette_selection,
                    frame.buffer_mut(),
                    None,
                );
            } else if app.picker.is_some() {
                paint_picker(
                    theme,
                    active_area,
                    &picker_query,
                    "type to filter files…",
                    &picker_rows,
                    picker_selection,
                    frame.buffer_mut(),
                    None,
                );
            } else if let Some(state) = &app.file_search {
                paint_picker(
                    theme,
                    active_area,
                    &state.query,
                    "type to search files…",
                    &file_search_rows,
                    state.selection,
                    frame.buffer_mut(),
                    None,
                );
            } else if let Some(title) = &replace_title {
                paint_list_overlay(
                    theme,
                    active_area,
                    title,
                    Role::Prompt,
                    &replace_rows,
                    replace_selection,
                    Role::PickerActive,
                    frame.buffer_mut(),
                    None,
                );
            } else if let Some(dir) = &browser_dir {
                paint_browser(
                    theme,
                    active_area,
                    dir,
                    &browser_rows,
                    browser_selection,
                    frame.buffer_mut(),
                    None,
                );
            } else if app.links_open {
                paint_list_overlay(
                    theme,
                    active_area,
                    "Links",
                    Role::LinkTitle,
                    &link_rows,
                    link_selection,
                    Role::LinkActive,
                    frame.buffer_mut(),
                    None,
                );
            } else if app.diag_open {
                paint_diagnostics(
                    theme,
                    active_area,
                    &active_buffer.diagnostics,
                    app.diag_selection,
                    spell_note.as_deref(),
                    frame.buffer_mut(),
                    None,
                );
            } else if app.stats_open {
                paint_stats(
                    theme,
                    active_area,
                    &app.stats,
                    &active_buffer.path.display().to_string(),
                    frame.buffer_mut(),
                    None,
                );
            } else if let Some(message) = &status_message {
                let prompt_area = Rect::new(
                    active_area.x,
                    active_area.y + active_content_h.saturating_sub(1) as u16,
                    active_area.width,
                    1,
                );
                paint_prompt(theme, prompt_area, message, frame.buffer_mut(), None);
            }

            // A pending `:` line, then a creation or quit prompt over whatever else
            // is shown.
            if app.command.is_some() {
                let prompt_area = Rect::new(
                    active_area.x,
                    active_area.y + active_content_h.saturating_sub(1) as u16,
                    active_area.width,
                    1,
                );
                let shown = format!(":{}", app.command_text);
                paint_prompt(theme, prompt_area, &shown, frame.buffer_mut(), None);
            }
            if let Some(prompt) = &confirm_text {
                let prompt_area = Rect::new(
                    active_area.x,
                    active_area.y + active_content_h.saturating_sub(1) as u16,
                    active_area.width,
                    1,
                );
                paint_prompt(theme, prompt_area, prompt, frame.buffer_mut(), None);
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

        match event::read()? {
            Event::Key(key) => {
                // A transient message lasts until the next key.
                app.status_message = None;
                let quit = if app.want_window_cmd {
                    app.want_window_cmd = false;
                    dispatch_window(app, key)
                } else {
                    let climbed = dispatch(app, key.code, key.modifiers, active_content_h);
                    if app.want_window_cmd {
                        continue; // wait for the window command key
                    }
                    climbed
                };
                if quit {
                    break;
                }
            }
            Event::Mouse(mouse) => {
                app.status_message = None;
                let frame = Frame {
                    width: size.width,
                    tree: tree_area,
                    leaves: &leaf_rects,
                    borders: &border_rects,
                };
                dispatch_mouse(app, mouse, &frame);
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
}

/// Route a mouse event. A mouse cannot quit emi, so this returns nothing.
fn dispatch_mouse(app: &mut App, mouse: MouseEvent, frame: &Frame) {
    // While an overlay or a confirmation is up, the mouse does nothing. The
    // document underneath is not what the keys are talking to either, and a
    // click that moved the focus behind an overlay would be a change with
    // nothing on screen to show it.
    if app.overlay_open() {
        // Including any drag in progress: an overlay opening mid-drag means
        // the border the pointer was holding is no longer on screen.
        app.drag_border = None;
        return;
    }
    let (column, row) = (mouse.column, mouse.row);
    match mouse.kind {
        // The wheel scrolls whatever the pointer is over and does not take
        // the focus, which is what a terminal, a browser and an editor all
        // do.
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
            let Some(&(view, area)) = leaf_at(frame.leaves, column, row) else {
                return;
            };
            let down = mouse.kind == MouseEventKind::ScrollDown;
            app.scroll_view_by(view, down, WHEEL_STEP, content_height(area));
        }
        MouseEventKind::Down(MouseButton::Left) => {
            if row < TAB_HEIGHT as u16 {
                if let Some(tab) =
                    ui::tab_at(&app.tab_names(), frame.width as usize, column as usize)
                {
                    app.select_view(tab);
                }
                return;
            }
            // A press on a border takes hold of it. The border is the only
            // thing on screen that is not part of a window, so there is
            // nothing else this could have meant.
            if let Some(index) = border_at(frame.borders, column, row) {
                app.drag_border = Some(index);
                return;
            }
            let Some(&(view, area)) = leaf_at(frame.leaves, column, row) else {
                return;
            };
            // The focus moves first, so a link opens in the window that was
            // clicked rather than in whichever one happened to be focused.
            app.select_view(view);
            // The status line is the window's last row and is not the
            // document.
            if row < area.y + area.height.saturating_sub(1) {
                app.click_in_document(view, area, column, row);
            }
        }
        MouseEventKind::Drag(MouseButton::Left) => {
            if let Some(index) = app.drag_border {
                app.tree.set_border(frame.tree, index, column);
            }
        }
        MouseEventKind::Up(MouseButton::Left) => app.drag_border = None,
        _ => {}
    }
}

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

/// A window's content rows: its rectangle less the status line it draws as
/// its own last row.
fn content_height(area: Rect) -> usize {
    area.height.saturating_sub(1) as usize
}

/// Route a key to the active mode. Returns `true` when the app should quit.
fn dispatch(app: &mut App, key: KeyCode, modifiers: KeyModifiers, height: usize) -> bool {
    if app.confirm_create.is_some() || app.confirm_replace || app.confirm_quit {
        return dispatch_confirm(app, key);
    }
    // A user's override beats every built-in key, chords included. Checked
    // before anything else so a binding can shadow even the chords emi
    // handles itself, which is the point of being able to rebind them.
    //
    // `Ctrl-W` is the exception: it is a prefix whose second key is read by
    // the event loop before dispatch ever sees it, so a binding for it would
    // silently never fire.
    let is_ctrl_w = key == KeyCode::Char('w') && modifiers.contains(KeyModifiers::CONTROL);
    if !is_ctrl_w && let Some(command) = rebound_command(app, key, modifiers, app.is_editing()) {
        return run_command(app, command);
    }
    // Ctrl-S saves from anywhere - the reader, an overlay, a prompt. It was
    // bound only in the editor's normal mode, which meant the key that is
    // supposed to mean "write this file" did nothing in the place most of a
    // session is spent.
    if key == KeyCode::Char('s') && modifiers.contains(KeyModifiers::CONTROL) {
        app.save_active();
        return false;
    }
    // A pending `:` line owns the keyboard until it resolves or is canceled.
    if app.command.is_some() {
        return dispatch_command(app, key, modifiers);
    }
    // The editor owns every key while it is up: `/` types a slash rather than
    // opening search, and a pending confirm still wins over it.
    if app.is_editing() {
        return match app.config.keymap {
            Keymap::Vim => match app.active_view().mode {
                Mode::Insert => dispatch_insert(app, key, modifiers),
                Mode::Visual => dispatch_visual(app, key, modifiers),
                Mode::Normal => dispatch_normal_vim(app, key, modifiers, height),
                Mode::Reading => unreachable!("the reader is routed below"),
            },
            Keymap::Modeless => dispatch_modeless_edit(app, key, modifiers),
        };
    }
    if app.active_view().search.open {
        return dispatch_search(app, key, modifiers);
    }
    if app.palette.is_some() {
        return dispatch_palette(app, key, modifiers);
    }
    if app.picker.is_some() {
        return dispatch_picker(app, key, modifiers);
    }
    if app.browser.is_some() {
        return dispatch_browser(app, key);
    }
    if app.file_search.is_some() {
        return dispatch_file_search(app, key, modifiers);
    }
    if app.replace.is_some() {
        return dispatch_replace(app, key, modifiers);
    }
    if app.links_open {
        return dispatch_links(app, key);
    }
    if app.stats_open {
        return dispatch_stats(app, key);
    }
    if app.diag_open {
        return dispatch_diagnostics(app, key);
    }
    if app.outline_open {
        return dispatch_outline(app, key);
    }
    // Normal mode over the rendered document. In the vim keymap the editing
    // keys are handled by the normal-mode dispatcher; in the modeless one they
    // mean the same thing as they did in the reader, plus the toggle.
    if app.config.keymap == Keymap::Modeless {
        return dispatch_modeless(app, key, modifiers, height);
    }
    dispatch_reading_vim(app, key, modifiers, height)
}

/// The vim keymap over the rendered reader.
///
/// The reader is emi's own layer rather than a vim buffer, so it keeps the
/// bindings milestones 1-3 settled. The vim keys that start editing are
/// honored here so there is a way in: `i`/`a`/`I`/`A`/`O` drop into insert
/// mode, `v`/`V` into visual. `o` is not among them because the reader already
/// spends it on the outline panel; `O` opens a line above instead.
fn dispatch_reading_vim(
    app: &mut App,
    key: KeyCode,
    modifiers: KeyModifiers,
    height: usize,
) -> bool {
    // A `g` is waiting for its second key. `gg` goes to the top; any other
    // key, Esc included, only cancels it, so `gx` does nothing rather than
    // half of something. The reader has no counts to carry (the digits select
    // views), so `G` is the end and nothing else.
    if app.active_view().pending.prefix == Some('g') {
        app.clear_pending();
        if key == KeyCode::Char('g') && !modifiers.contains(KeyModifiers::CONTROL) {
            app.scroll_to_top();
        }
        return false;
    }
    if !modifiers.contains(KeyModifiers::CONTROL)
        && let KeyCode::Char(ch) = key
    {
        match ch {
            'g' => app.active_view_mut().pending.prefix = Some('g'),
            'G' => {
                let max = app.max_scroll(height);
                app.active_view_mut().scroll = max;
            }
            'i' => app.set_mode(Mode::Insert),
            ':' => app.command = Some(Command::Save),
            'a' => {
                app.move_cursor_right();
                app.set_mode(Mode::Insert);
            }
            'I' => {
                app.move_cursor_line_start();
                app.set_mode(Mode::Insert);
            }
            'A' => {
                app.move_cursor_line_end();
                app.set_mode(Mode::Insert);
            }
            'O' => app.open_line(false),
            'v' => app.start_visual(false),
            'V' => app.start_visual(true),
            _ => {}
        }
        if matches!(
            ch,
            'g' | 'G' | 'i' | 'a' | 'I' | 'A' | 'O' | 'v' | 'V' | ':'
        ) {
            return false;
        }
    }
    dispatch_document(app, key, modifiers, height)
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

/// Add the spelling problems to a buffer's diagnostics, keeping line order.
fn attach_spelling(spell: &mut Spell, buffer: &mut Buffer) {
    let more = spell.check(&buffer.doc);
    if !more.is_empty() {
        buffer.diagnostics.extend(more);
        buffer.diagnostics.sort_by_key(|diagnostic| diagnostic.line);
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

/// Resolve one normal-mode key to a target cursor.
///
/// `inclusive` reports whether an operator should also take the character the
/// motion lands on, which is how `de` differs from `dw`.
fn vim_motion(app: &mut App, key: char, count: usize) -> Option<(Cursor, bool)> {
    let cursor = app.active_view().cursor;
    let text = app.active_buffer().text.clone();
    let one = |target: Cursor| (target, false);
    Some(match key {
        'h' => one(repeat_motion(cursor, count, |c| edit::move_left(&text, c))),
        'l' => one(repeat_motion(cursor, count, |c| edit::move_right(&text, c))),
        'j' => one(repeat_motion(cursor, count, |c| {
            edit::move_vertical(&text, c, c.col, 1).0
        })),
        'k' => one(repeat_motion(cursor, count, |c| {
            edit::move_vertical(&text, c, c.col, -1).0
        })),
        '0' => one(edit::move_line_start(cursor)),
        '$' => one(repeat_motion(cursor, count, |c| {
            edit::move_line_end(&text, c)
        })),
        'w' => one(repeat_motion(cursor, count, |c| edit::word_start(&text, c))),
        'b' => one(repeat_motion(cursor, count, |c| edit::word_prev(&text, c))),
        'e' => (
            repeat_motion(cursor, count, |c| edit::word_last(&text, c)),
            // `de` takes the character the motion landed on.
            true,
        ),
        'G' => {
            // `G` is the last line and `NG` is line N, as `Ngg` already
            // was. It read the count as a distance, and with the default
            // count of one a bare `G` went down a line rather than to the
            // end. Found in a pty, where `16G` landed on line 17.
            if count == 0 {
                one(edit::document_end(&text))
            } else {
                let last = edit::line_count(&text).saturating_sub(1);
                one(Cursor::new((count - 1).min(last), 0))
            }
        }
        _ => return None,
    })
}

/// Apply a motion `count` times, for the keys where repeating is meaningful.
fn repeat_motion(mut cursor: Cursor, count: usize, step: impl Fn(Cursor) -> Cursor) -> Cursor {
    for _ in 0..count.max(1) {
        cursor = step(cursor);
    }
    cursor
}

/// Yank the span a motion covers, the mirror of [`apply_operator`].
fn yank_motion(app: &mut App, motion: char, count: usize) {
    let index = app.active;
    let buffer_index = app.views[index].buffer;
    let text = app.buffers[buffer_index].text.clone();
    let start = app.views[index].cursor;
    let Some((target, inclusive)) = vim_motion(app, motion, count) else {
        return;
    };
    let range = edit::Range::between(&text, start, target, inclusive);
    let copied = slice(text.as_str(), range);
    app.copy_text(&copied, "motion");
    app.clipboard_linewise = false;
}

/// Run an operator over a motion's range: `d`/`c` plus a motion.
fn apply_operator(app: &mut App, operator: char, motion: char, count: usize) {
    let text = app.active_buffer().text.clone();
    let start = app.active_view().cursor;
    // `cw` is `ce` in vim: it stops at the end of the word rather than the start
    // of the next one, so the space after the word survives.
    let effective = if operator == 'c' && motion == 'w' {
        'e'
    } else {
        motion
    };
    let Some((target, inclusive)) = vim_motion(app, effective, count) else {
        return;
    };
    let range = edit::Range::between(&text, start, target, inclusive);
    if range.is_empty() {
        return;
    }
    app.apply_edit(|buffer, _| edit::delete_range(buffer, range));
    if operator == 'c' {
        // Change leaves the cursor in insert mode, ready for the replacement.
        app.set_mode(Mode::Insert);
    }
}

/// Look up a keybinding override, if the user set one for this mode.
///
/// `editor` selects the insert table over the normal one. Returns `None` when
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

/// The vim keymap's normal mode: motions, operators, and the keys that enter
/// insert or visual mode.
fn dispatch_normal_vim(
    app: &mut App,
    key: KeyCode,
    modifiers: KeyModifiers,
    height: usize,
) -> bool {
    if modifiers.contains(KeyModifiers::CONTROL) {
        if key == KeyCode::Char('r') {
            app.redo();
        }
        return false;
    }
    let KeyCode::Char(ch) = key else {
        return handle_normal_special(app, key, height);
    };

    let pending = app.active_view().pending;
    // A count: digits after a leading 1 build up, otherwise start a new one.
    if let Some(digit) = ch.to_digit(10)
        && !(ch == '0' && pending.count == 0)
    {
        let view = app.active_view_mut();
        view.pending.count = view.pending.count.saturating_mul(10) + digit as usize;
        return false;
    }

    // A prefix is waiting for its second key (`gg`).
    if let Some(prefix) = pending.prefix {
        let view = app.active_view_mut();
        view.pending = Pending::default();
        if prefix == 'g' && ch == 'g' {
            let cursor = if pending.count > 1 {
                Cursor::new(pending.count() - 1, 0)
            } else {
                edit::document_start()
            };
            app.active_view_mut().cursor = cursor;
            app.clamp_cursor();
        }
        return false;
    }

    // An operator is waiting for its motion.
    if let Some(operator) = pending.operator {
        app.active_view_mut().pending = Pending::default();
        if ch == operator {
            // `dd` / `cc` / `yy`: linewise.
            let count = pending.count();
            if operator == 'y' {
                let index = app.active;
                let buffer_index = app.views[index].buffer;
                let text = app.buffers[buffer_index].text.clone();
                let cursor = app.views[index].cursor;
                let mut end = Cursor::new(cursor.line, 0);
                for _ in 1..count {
                    end.line += 1;
                }
                let range = edit::Range::between(
                    &text,
                    Cursor::new(cursor.line, 0),
                    Cursor::new(end.line + 1, 0),
                    false,
                );
                let copied = slice(text.as_str(), range);
                app.copy_text(&copied, "line");
                app.clipboard_linewise = true;
                return false;
            }
            app.apply_edit(|text, cursor| edit::delete_lines(text, cursor, count));
            if operator == 'c' {
                app.set_mode(Mode::Insert);
            }
            return false;
        }
        if operator == 'y' {
            yank_motion(app, ch, pending.count);
            return false;
        }
        apply_operator(app, operator, ch, pending.count);
        return false;
    }

    match ch {
        'g' => app.active_view_mut().pending.prefix = Some('g'),
        'd' | 'c' | 'y' => app.active_view_mut().pending.operator = Some(ch),
        'p' => {
            app.clear_pending();
            app.paste_after(false);
        }
        'P' => {
            app.clear_pending();
            app.paste_after(true);
        }
        'u' => {
            app.clear_pending();
            app.undo();
        }
        ':' => {
            app.clear_pending();
            app.command = Some(Command::Save);
        }
        'x' => {
            let count = pending.count();
            let text = app.active_buffer().text.clone();
            let start = app.active_view().cursor;
            let end = repeat_motion(start, count, |c| edit::move_right(&text, c));
            let range = edit::Range::between(&text, start, end, false);
            app.clear_pending();
            if !range.is_empty() {
                app.apply_edit(|buffer, _| edit::delete_range(buffer, range));
            }
            return false;
        }
        'i' => {
            app.clear_pending();
            app.set_mode(Mode::Insert);
        }
        'a' => {
            app.clear_pending();
            app.move_cursor_right();
            app.set_mode(Mode::Insert);
        }
        'I' => {
            app.clear_pending();
            app.move_cursor_line_start();
            app.set_mode(Mode::Insert);
        }
        'A' => {
            app.clear_pending();
            app.move_cursor_line_end();
            app.set_mode(Mode::Insert);
        }
        'o' => {
            app.clear_pending();
            app.open_line(true);
        }
        'O' => {
            app.clear_pending();
            app.open_line(false);
        }
        'v' => {
            app.clear_pending();
            app.start_visual(false);
        }
        'V' => {
            app.clear_pending();
            app.start_visual(true);
        }
        _ => {
            // Raw: zero means no count was typed, which `G` has to know.
            // Every repeating motion treats zero as one.
            let count = pending.count;
            app.clear_pending();
            // A plain motion moves the cursor without changing the text.
            if let Some((target, _)) = vim_motion(app, ch, count) {
                app.set_cursor(target);
                return false;
            }
            return handle_normal_special(app, key, height);
        }
    }
    false
}

/// Normal-mode keys that are not plain characters.
fn handle_normal_special(app: &mut App, key: KeyCode, height: usize) -> bool {
    match key {
        // Normal mode over the source: Esc goes back to the rendered reader.
        KeyCode::Esc => app.set_mode(Mode::Reading),
        KeyCode::Left => app.move_cursor_left(),
        KeyCode::Right => app.move_cursor_right(),
        KeyCode::Up => app.move_cursor_vertical(-1),
        KeyCode::Down => app.move_cursor_vertical(1),
        KeyCode::Home => app.move_cursor_line_start(),
        KeyCode::End => app.move_cursor_line_end(),
        KeyCode::PageUp => app.scroll_up_by(height),
        KeyCode::PageDown => app.scroll_down_by(height),
        _ => {}
    }
    false
}

/// Keys while a view is in insert mode. Typing goes straight to the buffer.
fn dispatch_insert(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    match key {
        KeyCode::Esc => {
            app.clear_pending();
            // Leaving insert puts the cursor on the last typed character, as
            // vim does, so a second Esc has somewhere to go.
            let view = app.active_view_mut();
            if view.cursor.col > 0 {
                view.cursor.col -= 1;
            }
            app.set_mode(Mode::Normal);
        }
        KeyCode::Enter => app.insert_newline(),
        KeyCode::Tab => app.insert_tab(),
        KeyCode::Backspace => app.backspace(),
        KeyCode::Delete => app.delete_forward(),
        KeyCode::Left => app.move_cursor_left(),
        KeyCode::Right => app.move_cursor_right(),
        KeyCode::Up => app.move_cursor_vertical(-1),
        KeyCode::Down => app.move_cursor_vertical(1),
        KeyCode::Home => app.move_cursor_line_start(),
        KeyCode::End => app.move_cursor_line_end(),
        KeyCode::Char(ch) if modifiers.contains(KeyModifiers::CONTROL) => {
            let _ = ch; // control chords are unbound in insert mode for now
        }
        KeyCode::Char(ch) => app.insert_char(ch),
        _ => {}
    }
    false
}

/// Keys while a view is in visual mode: motions extend the selection, and the
/// operators act on it.
fn dispatch_visual(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    if modifiers.contains(KeyModifiers::CONTROL) {
        return false;
    }
    let KeyCode::Char(ch) = key else {
        if key == KeyCode::Esc {
            app.clear_selection();
        }
        return false;
    };
    match ch {
        'v' | 'V' => app.clear_selection(),
        'h' => app.move_cursor_left(),
        'l' => app.move_cursor_right(),
        'j' => app.move_cursor_vertical(1),
        'k' => app.move_cursor_vertical(-1),
        '0' => app.move_cursor_line_start(),
        '$' => app.move_cursor_line_end(),
        'w' => {
            let text = app.active_buffer().text.clone();
            let cursor = app.active_view().cursor;
            app.set_cursor(edit::word_start(&text, cursor));
        }
        'b' => {
            let text = app.active_buffer().text.clone();
            let cursor = app.active_view().cursor;
            app.set_cursor(edit::word_prev(&text, cursor));
        }
        'x' | 'd' => {
            let Some(range) = app.selection_range() else {
                return false;
            };
            app.clear_selection();
            if !range.is_empty() {
                app.apply_edit(|text, _| edit::delete_range(text, range));
            }
        }
        'y' => {
            let linewise = app.active_view().visual_linewise;
            let Some(range) = app.selection_range() else {
                return false;
            };
            let buffer_index = app.active_view().buffer;
            let text = app.buffers[buffer_index].text.clone();
            let copied = slice(text.as_str(), range);
            app.copy_text(&copied, "selection");
            app.clipboard_linewise = linewise;
            app.clear_selection();
        }
        'c' => {
            let Some(range) = app.selection_range() else {
                return false;
            };
            app.clear_selection();
            if !range.is_empty() {
                app.apply_edit(|text, _| edit::delete_range(text, range));
                app.set_mode(Mode::Insert);
            }
        }
        _ => {}
    }
    false
}

/// The modeless (CUA) keymap. Typing and the arrow keys work in the editor;
/// the same keys mean scrolling in the reader, so this file keeps the reading
/// bindings the earlier milestones settled and only varies how the editor is
/// entered and left.
fn dispatch_modeless(app: &mut App, key: KeyCode, modifiers: KeyModifiers, height: usize) -> bool {
    match key {
        // F2 works whether or not the editor is up; `e` only from the reader,
        // since in the editor `e` is just a letter to type.
        KeyCode::F(2) => {
            app.toggle_mode();
            return false;
        }
        KeyCode::Char('e') => {
            app.set_mode(Mode::Insert);
            return false;
        }
        // The command line is reachable from the reader under either keymap.
        KeyCode::Char(':') => {
            app.command = Some(Command::Save);
            return false;
        }
        _ => {}
    }
    dispatch_document(app, key, modifiers, height)
}

/// Keys while the modeless editor is up.
fn dispatch_modeless_edit(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    match key {
        // One editing state means one way out: back to the reader.
        KeyCode::Esc => app.set_mode(Mode::Reading),
        // Undo and redo take keys with no terminal meaning of their own.
        // `Ctrl-Z` would be the obvious choice for undo and is deliberately
        // avoided: most terminals read it as SIGTSTP and suspend the process
        // before the program ever sees it.
        KeyCode::Char('u') if modifiers.contains(KeyModifiers::CONTROL) => {
            app.undo();
        }
        KeyCode::Char('r') if modifiers.contains(KeyModifiers::CONTROL) => {
            app.redo();
        }
        // Copy and paste, the CUA-shaped equivalents of the vim yank keys.
        KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => {
            app.copy_selection();
        }
        KeyCode::Char('v') if modifiers.contains(KeyModifiers::CONTROL) => {
            app.paste();
        }
        KeyCode::Enter => app.insert_newline(),
        KeyCode::Tab => app.insert_tab(),
        KeyCode::Backspace => app.backspace(),
        KeyCode::Delete => app.delete_forward(),
        KeyCode::Left => app.move_cursor_left(),
        KeyCode::Right => app.move_cursor_right(),
        KeyCode::Up => app.move_cursor_vertical(-1),
        KeyCode::Down => app.move_cursor_vertical(1),
        KeyCode::Home => app.move_cursor_line_start(),
        KeyCode::End => app.move_cursor_line_end(),
        KeyCode::PageUp => app.move_cursor_vertical(-5),
        KeyCode::PageDown => app.move_cursor_vertical(5),
        // A typed character is inserted whatever SHIFT says about it: a
        // terminal reports a capital letter as the letter plus SHIFT, and an
        // arm that matched on the modifier used to swallow every one of
        // them, so the modeless editor could not type a capital.
        KeyCode::Char(ch) => app.insert_char(ch),
        _ => {}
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
        _ => {}
    }
    false
}

/// Run a command and turn its outcome into the event loop's quit flag.
///
/// `Unavailable` closes the palette: an entry that cannot run right now
/// should not leave the palette up claiming success.
fn run_command(app: &mut App, command: Command) -> bool {
    match command.run(app) {
        Outcome::Quit => true,
        Outcome::Done => false,
        Outcome::Unavailable => {
            app.palette = None;
            false
        }
    }
}

/// The file-creation, replace-all and quit confirmations.
fn dispatch_confirm(app: &mut App, key: KeyCode) -> bool {
    if app.confirm_quit {
        return match key {
            // Write every unsaved buffer and leave.
            KeyCode::Char('w') | KeyCode::Char('W') => {
                app.confirm_quit = false;
                let ok = app.save_all_modified();
                if ok {
                    return true;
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
            _ => {}
        },
        ReplaceField::List => match key {
            KeyCode::Tab => app.replace_cycle_field(true),
            KeyCode::BackTab => app.replace_cycle_field(false),
            KeyCode::Char('j') | KeyCode::Down => app.replace_move(1),
            KeyCode::Char('k') | KeyCode::Up => app.replace_move(-1),
            KeyCode::Char(' ') => app.replace_toggle(),
            KeyCode::Char('a') => app.replace_toggle_all(),
            KeyCode::Enter => app.request_replace(),
            KeyCode::Esc | KeyCode::Char('q') => app.replace = None,
            _ => {}
        },
    }
    false
}

fn dispatch_links(app: &mut App, key: KeyCode) -> bool {
    match key {
        KeyCode::Char('j') | KeyCode::Down => app.link_move(1),
        KeyCode::Char('k') | KeyCode::Up => app.link_move(-1),
        KeyCode::Enter => app.follow_link(SplitMode::SameView),
        KeyCode::Char('v') => app.follow_link(SplitMode::Split(Direction::SideBySide)),
        KeyCode::Char('s') => app.follow_link(SplitMode::Split(Direction::Stacked)),
        KeyCode::Char('y') => app.copy_selected_link(),
        KeyCode::Esc | KeyCode::Char('q') => app.links_open = false,
        _ => {}
    }
    false
}

/// Keys while the palette is up: type to filter, arrows to move, Enter to
/// run, Esc to leave.
fn dispatch_palette(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    match key {
        KeyCode::Esc => app.close_palette(),
        KeyCode::Enter => {
            let Some(command) = app.palette_command() else {
                app.close_palette();
                return false;
            };
            // Close first: the command may want the whole screen.
            app.close_palette();
            return run_command(app, command);
        }
        KeyCode::Up => app.palette_move(-1),
        KeyCode::Down => app.palette_move(1),
        KeyCode::PageUp => app.palette_move(-10),
        KeyCode::PageDown => app.palette_move(10),
        KeyCode::Backspace => {
            if let Some(palette) = &mut app.palette {
                palette.query.pop();
            }
            app.refresh_palette();
        }
        KeyCode::Char(ch) if !modifiers.contains(KeyModifiers::CONTROL) => {
            if let Some(palette) = &mut app.palette {
                palette.query.push(ch);
            }
            app.refresh_palette();
        }
        _ => {}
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
        KeyCode::Char('j') | KeyCode::Down => app.picker_move(1),
        KeyCode::Char('k') | KeyCode::Up => app.picker_move(-1),
        KeyCode::Enter => app.picker_activate(),
        KeyCode::Esc => app.picker = None,
        _ => {}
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
        _ => {}
    }
    false
}

fn dispatch_browser(app: &mut App, key: KeyCode) -> bool {
    match key {
        KeyCode::Char('j') | KeyCode::Down => app.browser_move(1),
        KeyCode::Char('k') | KeyCode::Up => app.browser_move(-1),
        KeyCode::Enter => app.browser_activate(),
        KeyCode::Char('h') | KeyCode::Backspace => app.browser_up(),
        KeyCode::Esc | KeyCode::Char('q') => app.browser = None,
        _ => {}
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
        KeyCode::Esc => {
            let view = app.active_view_mut();
            view.search.open = false;
            view.search.query.clear();
            view.search.pattern = None;
            view.search.matches.clear();
            view.search.cursor = 0;
        }
        _ => {}
    }
    false
}

fn dispatch_stats(app: &mut App, _key: KeyCode) -> bool {
    app.stats_open = false;
    false
}

fn dispatch_diagnostics(app: &mut App, key: KeyCode) -> bool {
    match key {
        KeyCode::Char('j') | KeyCode::Down => {
            let len = app.active_buffer().diagnostics.len();
            app.diag_selection = (app.diag_selection + 1).min(len.saturating_sub(1));
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.diag_selection = app.diag_selection.saturating_sub(1);
        }
        KeyCode::Enter => app.jump_to_diagnostic(),
        KeyCode::Char('a') => app.add_word_from_diagnostic(),
        KeyCode::Esc | KeyCode::Char('q') => app.diag_open = false,
        _ => {}
    }
    false
}

fn dispatch_outline(app: &mut App, key: KeyCode) -> bool {
    match key {
        KeyCode::Char('j') | KeyCode::Down => {
            let len = app.active_buffer().doc.headings.len();
            app.outline_selection = (app.outline_selection + 1).min(len.saturating_sub(1));
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.outline_selection = app.outline_selection.saturating_sub(1);
        }
        KeyCode::Enter => {
            app.jump_to_heading(app.outline_selection);
            app.outline_open = false;
        }
        KeyCode::Char('o') | KeyCode::Esc => app.outline_open = false,
        _ => {}
    }
    false
}

fn dispatch_document(app: &mut App, key: KeyCode, modifiers: KeyModifiers, height: usize) -> bool {
    // F1 opens the palette too. Ctrl-Shift-P is the conventional chord, but
    // not every terminal can send it, and a feature reachable only through a
    // chord some terminals lack is not really reachable.
    if key == KeyCode::F(1) {
        app.open_palette();
        return false;
    }
    if modifiers.contains(KeyModifiers::CONTROL) {
        match key {
            KeyCode::Char('w') => app.want_window_cmd = true,
            // Ctrl-Shift-P opens the command palette; Ctrl-P is still the
            // file picker, which is what it has always been. Matched on the
            // upper case character rather than on the SHIFT modifier, because
            // that is what a terminal reports for the chord.
            KeyCode::Char('P') => app.open_palette(),
            KeyCode::Char('p') => app.open_picker(),
            KeyCode::Char('b') => app.open_browser(),
            KeyCode::Char('f') => app.open_file_search(),
            _ => {}
        }
        // A lone Ctrl-W waits for its command key; other Ctrl combos that are
        // unbound do nothing in reading mode.
        return false;
    }
    match key {
        KeyCode::Char('q') | KeyCode::Esc => return request_quit(app),
        KeyCode::Char('j') | KeyCode::Down => app.scroll_down(),
        KeyCode::Char('k') | KeyCode::Up => app.scroll_up(),
        KeyCode::PageDown => app.scroll_down_by(height),
        KeyCode::PageUp => app.scroll_up_by(height),
        KeyCode::Home => app.active_view_mut().scroll = 0,
        KeyCode::End => {
            let max = app.max_scroll(height);
            app.active_view_mut().scroll = max;
        }
        KeyCode::Char('h') => {
            app.active_view_mut().x_scroll = app.active_view().x_scroll.saturating_sub(1);
        }
        KeyCode::Char('l') => {
            app.active_view_mut().x_scroll = app.active_view().x_scroll.saturating_add(1);
        }
        KeyCode::Char('z') => {
            let wrap = app.active_view().wrap;
            app.active_view_mut().wrap = !wrap;
            app.invalidate_layout();
        }
        // Space toggles the first task checkbox on screen. It does not scroll:
        // a key that means one thing with a checkbox in view and another
        // without is worse than a reader without space-to-page.
        KeyCode::Char(' ') => {
            app.toggle_visible_task();
        }
        KeyCode::Char('o') => app.outline_open = true,
        KeyCode::Char('/') => app.open_search(),
        KeyCode::Char('[') => app.step_heading(-1),
        KeyCode::Char(']') => app.step_heading(1),
        KeyCode::Char('f') => {
            let collapsed = app.active_view().frontmatter_collapsed;
            app.active_view_mut().frontmatter_collapsed = !collapsed;
            app.invalidate_layout();
        }
        KeyCode::Char('S') => app.open_stats(),
        KeyCode::Char('D') => app.open_diagnostics(),
        KeyCode::Char('L') => app.open_links(),
        KeyCode::Char('F') => {
            app.jump_footnote();
        }
        KeyCode::Char('M') => {
            app.reveal_image();
        }
        KeyCode::Char('R') => app.open_replace(),
        KeyCode::Tab => app.next_view(),
        KeyCode::BackTab => app.previous_view(),
        KeyCode::Char(digit @ '1'..='9') => {
            let index = digit as usize - '1' as usize;
            app.select_view(index);
        }
        _ => {}
    }
    false
}

/// Handle the second key of a `Ctrl-W` window command. Returns `true` to quit.
fn dispatch_window(app: &mut App, key: crossterm::event::KeyEvent) -> bool {
    match key.code {
        // A second Ctrl-W or a `w` moves to the next window.
        KeyCode::Char('w') => {
            app.focus_window(1);
            false
        }
        KeyCode::Char('p') => {
            app.focus_window(-1);
            false
        }
        KeyCode::Char('s') => {
            app.split(SplitMode::Split(Direction::Stacked));
            false
        }
        KeyCode::Char('v') => {
            app.split(SplitMode::Split(Direction::SideBySide));
            false
        }
        KeyCode::Char('q') => app.close_active(),
        KeyCode::Char('o') => {
            app.keep_only();
            false
        }
        KeyCode::Char('=') => {
            app.equalize();
            false
        }
        KeyCode::Char('+') => {
            app.resize_window(Axis::Height, Grow::Increase);
            false
        }
        KeyCode::Char('-') => {
            app.resize_window(Axis::Height, Grow::Decrease);
            false
        }
        KeyCode::Char('>') => {
            app.resize_window(Axis::Width, Grow::Increase);
            false
        }
        KeyCode::Char('<') => {
            app.resize_window(Axis::Width, Grow::Decrease);
            false
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::App;
    use super::ArgsAction;
    use super::Command;
    use super::Keymap;
    use super::Mode;
    use super::PaletteState;
    use super::SplitMode;
    use super::dispatch;
    use super::dispatch_mouse;
    use super::resolve_args;
    use crate::core::config;
    use crate::core::config::{Config, Session, SessionView, ThemeName};
    use crate::core::edit::Cursor;
    use crate::core::model::Role;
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
    fn no_args_restores_the_session_rather_than_printing_usage() {
        // `emi` on its own means "pick up where I left off"; usage is what
        // main falls back to when there is no session to pick up.
        assert_eq!(resolve_args(&[]), ArgsAction::Restore);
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
                keymap: None,
                theme: None,
            }
        );
        assert_eq!(
            resolve_args(&["a.md".into(), "b.md".into()]),
            ArgsAction::Open {
                paths: vec!["a.md".into(), "b.md".into()],
                keymap: None,
                theme: None,
            }
        );
    }

    #[test]
    fn the_keymap_flag_selects_the_keymap() {
        let open = |args: &[&str]| match resolve_args(
            &args.iter().map(|s| (*s).to_string()).collect::<Vec<_>>(),
        ) {
            ArgsAction::Open { paths, keymap, .. } => (paths, keymap),
            other => panic!("expected an open, got {other:?}"),
        };
        assert_eq!(
            open(&["--keymap=modeless", "a.md"]).1,
            Some(Keymap::Modeless)
        );
        assert_eq!(
            open(&["--keymap", "modeless", "a.md"]).1,
            Some(Keymap::Modeless)
        );
        assert_eq!(open(&["-k", "modeless", "a.md"]).1, Some(Keymap::Modeless));
        assert_eq!(open(&["-k", "vim", "a.md"]).1, Some(Keymap::Vim));
        // The flag may sit after the paths.
        assert_eq!(
            open(&["a.md", "--keymap=modeless"]).1,
            Some(Keymap::Modeless)
        );
        // Paths survive either way.
        assert_eq!(
            open(&["--keymap=modeless", "a.md", "b.md"]).0,
            vec![PathBuf::from("a.md"), PathBuf::from("b.md")]
        );
        // No flag means no flag, so the environment and the file still
        // get their say.
        assert_eq!(open(&["a.md"]).1, None);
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

    #[test]
    fn an_unknown_keymap_is_a_usage_error() {
        assert_eq!(
            resolve_args(&["--keymap=nope".into(), "a.md".into()]),
            ArgsAction::Usage
        );
        assert_eq!(resolve_args(&["--keymap".into()]), ArgsAction::Usage);
        assert_eq!(resolve_args(&["-k".into()]), ArgsAction::Usage);
        // A file named like a flag is still a usage error, as before.
        assert_eq!(resolve_args(&["--nope".into()]), ArgsAction::Usage);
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
        let leaves = [(0usize, Rect::new(0, 1, 80, 40))];
        app.relayout_view(0, 80);
        let layout = &app.views[0].layout;
        assert_eq!(layout.images.len(), 1);
        assert_eq!((layout.images[0].cols, layout.images[0].rows), (40, 15));
        let first = layout.images[0].row;
        let placed = app.image_placements(&leaves);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].id, 1);
        assert_eq!((placed[0].col, placed[0].row), (0, 1 + first as u16));
        assert_eq!((placed[0].cols, placed[0].rows), (40, 15));
        assert_eq!(placed[0].crop, (0, 0, 400, 300));
        // Scrolled so the top three reserved rows are gone: the picture
        // starts at the pane's first row and shows its lower four fifths.
        app.views[0].scroll = first + 3;
        let placed = app.image_placements(&leaves);
        assert_eq!(placed[0].row, 1);
        assert_eq!(placed[0].rows, 12);
        assert_eq!(placed[0].crop, (0, 60, 400, 240));
        // A short pane cuts the bottom: five rows show, the top third.
        app.views[0].scroll = first;
        let short = [(0usize, Rect::new(0, 1, 80, 6))];
        let placed = app.image_placements(&short);
        assert_eq!(placed[0].rows, 5);
        assert_eq!(placed[0].crop, (0, 0, 400, 100));
        // A status message takes the last content row, so one row fewer.
        app.status_message = Some("hello".to_string());
        assert_eq!(app.image_placements(&short)[0].rows, 4);
        app.status_message = None;
        // An overlay over the window hides the picture; the editor shows
        // the source and has no picture to show.
        app.diag_open = true;
        assert!(app.image_placements(&leaves).is_empty());
        app.diag_open = false;
        app.set_mode(Mode::Normal);
        assert!(app.image_placements(&leaves).is_empty());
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

    fn open_one(tag: &str, body: &str) -> (App, PathBuf) {
        let path = temp_markdown(tag, body);
        let app = App::open(&path).expect("open app");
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
        app.split(SplitMode::Split(Direction::SideBySide));
        app.active = 0;
        // Row zero is the tab bar, whatever the windows below it are.
        let names = app.tab_names();
        let second = names[0].chars().count() + 3 + 2;
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), second as u16, 0),
            &frame(&two_panes().0, &[], 80),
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
        let pane = vec![(0, Rect::new(0, 1, 40, 9))];
        let only = frame(&pane, &[], 40);
        // Display row 1 is the second item; the tab bar is row 0.
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 0, 2),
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
        let pane = vec![(0, Rect::new(0, 1, 40, 9))];
        let only = frame(&pane, &[], 40);
        // `See ` is four columns, so the link starts at column 4.
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Down(MouseButton::Left), 5, 1),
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
        app.set_mode(Mode::Insert);
        let pane = vec![(0, Rect::new(0, 1, 40, 9))];
        let only = frame(&pane, &[], 40);
        let click = |app: &mut App, column: u16, row: u16| {
            dispatch_mouse(
                app,
                mouse_at(MouseEventKind::Down(MouseButton::Left), column, row),
                &only,
            );
        };

        click(&mut app, 6, 1);
        assert_eq!(app.active_view().cursor, Cursor::new(0, 6));
        // Column 2 is inside the tab, which is one character wide to the
        // buffer and four columns wide on screen.
        click(&mut app, 2, 2);
        assert_eq!(app.active_view().cursor, Cursor::new(1, 0));
        click(&mut app, 4, 2);
        assert_eq!(app.active_view().cursor, Cursor::new(1, 1));
        // The right half of the second wide character.
        click(&mut app, 3, 3);
        assert_eq!(app.active_view().cursor, Cursor::new(2, 1));
        // Past the end of a line stops at its end.
        click(&mut app, 39, 1);
        assert_eq!(app.active_view().cursor.line, 0);
        assert!(app.active_view().cursor.col <= 10);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_click_on_prose_or_a_status_line_only_moves_the_focus() {
        // Nothing to do, and inventing something - a jump, a selection, a
        // cursor the reader does not have - would be a surprise.
        let source = "Just a paragraph of prose.\n";
        let (mut app, path) = open_one("clickprose", source);
        let before = app.buffers[0].text.clone();
        let pane = vec![(0, Rect::new(0, 1, 40, 9))];
        let only = frame(&pane, &[], 40);
        for (column, row) in [(5u16, 1u16), (5, 9)] {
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
        assert_eq!(app.drag_border, Some(0));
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
        assert_eq!(app.drag_border, None);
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
        app.drag_border = Some(0);
        dispatch_mouse(
            &mut app,
            mouse_at(MouseEventKind::Drag(MouseButton::Left), 0, 4),
            &only,
        );
        let width = app.tree.rects(only.tree)[0].1.width;
        assert!(
            width >= 80 / 5,
            "a fifth of the width at least, got {width}"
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

    #[test]
    fn the_browser_lists_a_directory_for_a_file_opened_by_a_bare_name() {
        // `Path::new("README.md").parent()` is `Some("")`, so the browser
        // was handed an empty directory and painted an empty screen. cargo
        // runs a test with the package root as its working directory, which
        // makes this exactly the `emi README.md` case.
        let mut app = App::open(Path::new("README.md")).expect("open app");
        app.open_browser();
        let browser = app.browser.as_ref().expect("the browser is open");
        assert!(
            !browser.dir.as_os_str().is_empty(),
            "an empty directory lists nothing"
        );
        assert!(
            browser
                .entries
                .iter()
                .any(|entry| entry.name == "README.md"),
            "the file emi has open should be in its own directory: {:?}",
            browser.entries.iter().map(|e| &e.name).collect::<Vec<_>>()
        );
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
        // And nothing is left in the temp directory under emi's name.
        let leftovers = std::fs::read_dir(std::env::temp_dir())
            .expect("temp dir")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("emi-export-")
            })
            .count();
        assert_eq!(leftovers, 0, "a temporary file was left behind");
        let _ = std::fs::remove_file(&kept);
        let _ = std::fs::remove_file(&path);
    }

    /// Feed a key sequence to the vim keymap.
    fn vim_keys(app: &mut App, keys: &str) {
        for ch in keys.chars() {
            let code = match ch {
                '\u{1b}' => KeyCode::Esc,
                '\u{7f}' => KeyCode::Backspace,
                c => KeyCode::Char(c),
            };
            dispatch(app, code, KeyModifiers::NONE, 20);
        }
    }

    /// Feed a key sequence to the modeless keymap.
    fn modeless_keys(app: &mut App, keys: &str) {
        for ch in keys.chars() {
            dispatch(app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
    }

    fn modeless_config() -> Config {
        Config {
            keymap: Keymap::Modeless,
            ..Config::default()
        }
    }

    fn open_vim(tag: &str, body: &str) -> App {
        let path = temp_markdown(tag, body);
        App::open_with(&path, Config::default()).expect("open app")
    }

    #[test]
    fn vim_motions_walk_the_buffer() {
        let mut app = open_vim("motions", "alpha beta\ngamma\n");
        app.set_mode(Mode::Normal);
        // w, e, b and $ over the first line.
        vim_keys(&mut app, "w");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 6));
        vim_keys(&mut app, "e");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 9));
        vim_keys(&mut app, "b");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 6));
        vim_keys(&mut app, "$");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 10));
        vim_keys(&mut app, "0");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 0));
        // j/k cross lines.
        vim_keys(&mut app, "j");
        assert_eq!(app.active_view().cursor.line, 1);
        vim_keys(&mut app, "k");
        assert_eq!(app.active_view().cursor.line, 0);
    }

    #[test]
    fn vim_count_repeats_a_motion() {
        let mut app = open_vim("count", "a b c d e\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "3w");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 6));
    }

    #[test]
    fn vim_delete_operator_cuts_by_motion_and_by_line() {
        let mut app = open_vim("ops", "foo bar baz\nsecond\nthird\n");
        app.set_mode(Mode::Normal);
        // `dw` takes the word and the space after it.
        vim_keys(&mut app, "dw");
        assert_eq!(app.active_buffer().text, "bar baz\nsecond\nthird\n");
        // `dd` removes the whole line the cursor is on, which is now the first.
        vim_keys(&mut app, "dd");
        assert_eq!(app.active_buffer().text, "second\nthird\n");
    }

    #[test]
    fn vim_counted_dd_removes_several_lines() {
        let mut app = open_vim("ddcount", "one\ntwo\nthree\nfour\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "j2dd");
        assert_eq!(app.active_buffer().text, "one\nfour\n");
    }

    #[test]
    fn vim_cw_replaces_a_word_and_leaves_insert_mode() {
        let mut app = open_vim("change", "one two three\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "cw");
        assert_eq!(app.active_buffer().text, " two three\n");
        assert_eq!(app.active_view().mode, Mode::Insert);
        // The cursor is ready for the replacement text.
        vim_keys(&mut app, "X");
        assert_eq!(app.active_buffer().text, "X two three\n");
    }

    #[test]
    fn vim_open_line_below_inserts_a_blank_line() {
        let mut app = open_vim("open", "one\ntwo\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "o");
        assert_eq!(app.active_buffer().text, "one\n\ntwo\n");
        assert_eq!(app.active_view().mode, Mode::Insert);
        assert_eq!(app.active_view().cursor, Cursor::new(1, 0));
    }

    #[test]
    fn vim_x_removes_the_character_under_the_cursor() {
        let mut app = open_vim("x", "abcd\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "x");
        assert_eq!(app.active_buffer().text, "bcd\n");
        // A count removes that many.
        vim_keys(&mut app, "3x");
        assert_eq!(app.active_buffer().text, "\n");
    }

    #[test]
    fn vim_escape_leaves_insert_mode_and_steps_the_cursor_back() {
        let mut app = open_vim("escape", "abc\n");
        app.set_mode(Mode::Insert);
        vim_keys(&mut app, "XY");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 2));
        vim_keys(&mut app, "\u{1b}");
        assert_eq!(app.active_view().mode, Mode::Normal);
        // Vim rests the normal cursor on the last character typed.
        assert_eq!(app.active_view().cursor, Cursor::new(0, 1));
        // A second Escape leaves the source for the reader.
        vim_keys(&mut app, "\u{1b}");
        assert_eq!(app.active_view().mode, Mode::Reading);
        assert!(!app.is_editing());
    }

    #[test]
    fn vim_visual_selects_and_deletes_a_range() {
        let mut app = open_vim("visual", "hello world\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "v");
        assert_eq!(app.active_view().mode, Mode::Visual);
        vim_keys(&mut app, "lll");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 3));
        // Inclusive of both ends: "hell".
        vim_keys(&mut app, "x");
        assert_eq!(app.active_buffer().text, "o world\n");
        assert_eq!(app.active_view().mode, Mode::Normal);
    }

    #[test]
    fn vim_visual_line_selects_whole_lines() {
        let mut app = open_vim("visualline", "one\ntwo\nthree\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "Vj");
        vim_keys(&mut app, "x");
        assert_eq!(app.active_buffer().text, "three\n");
    }

    #[test]
    fn the_modeless_keymap_types_and_navigates() {
        let path = temp_markdown("modeless", "abc\n");
        let mut app = App::open_with(&path, modeless_config()).expect("open");
        assert_eq!(app.config.keymap, Keymap::Modeless);
        // `e` drops into the editor and types.
        modeless_keys(&mut app, "e");
        assert!(app.is_editing());
        modeless_keys(&mut app, "Z");
        assert_eq!(app.active_buffer().text, "Zabc\n");
        // Escape leaves it, and the reading keys work again.
        dispatch(&mut app, KeyCode::Esc, KeyModifiers::NONE, 20);
        assert!(!app.is_editing());
    }

    #[test]
    fn the_two_keymaps_disagree_only_about_entering_the_editor() {
        // The same source, the same result, reached two ways.
        let mut vim = open_vim("parity-vim", "abc\n");
        vim.set_mode(Mode::Insert);
        vim_keys(&mut vim, "Q");

        let path = temp_markdown("parity-modeless", "abc\n");
        let mut modeless = App::open_with(&path, modeless_config()).expect("open");
        modeless_keys(&mut modeless, "eQ");

        assert_eq!(vim.active_buffer().text, modeless.active_buffer().text);
    }

    #[test]
    fn the_vim_keymap_gets_into_the_editor_from_the_reader() {
        let mut app = open_vim("entry", "alpha beta\ngamma\n");
        assert_eq!(app.active_view().mode, Mode::Reading);
        // `i` drops into typing.
        vim_keys(&mut app, "i");
        assert_eq!(app.active_view().mode, Mode::Insert);
        assert!(app.is_editing());
        // `v` drops into visual over the source instead.
        app.set_mode(Mode::Reading);
        vim_keys(&mut app, "v");
        assert_eq!(app.active_view().mode, Mode::Visual);
    }

    #[test]
    fn the_reader_keeps_its_own_keys_under_the_vim_keymap() {
        let mut app = open_vim("readerkeys", "# Title\n\nBody.\n");
        // `o` is the outline in the reader, not "open a line below", and `q`
        // still quits.
        vim_keys(&mut app, "o");
        assert!(app.outline_open);
        assert_eq!(app.active_view().mode, Mode::Reading);
    }

    /// One undo step per edit, and every typed character is an edit.
    fn undo_times(app: &mut App, times: usize) {
        for _ in 0..times {
            dispatch(app, KeyCode::Char('u'), KeyModifiers::NONE, 20);
        }
    }

    fn redo_times(app: &mut App, times: usize) {
        for _ in 0..times {
            dispatch(app, KeyCode::Char('r'), KeyModifiers::CONTROL, 20);
        }
    }

    #[test]
    fn undo_and_redo_walk_the_buffers_history() {
        let mut app = open_vim("undo", "ab\n");
        app.set_mode(Mode::Normal);
        // `A` jumps to the end of the line and drops into insert; each typed
        // character is its own step, so this is four edits.
        vim_keys(&mut app, "Aab");
        vim_keys(&mut app, "\u{1b}");
        vim_keys(&mut app, "Aab");
        vim_keys(&mut app, "\u{1b}");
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
        let mut app = open_vim("undo-clean", "ab\n");
        assert!(!app.active_buffer().modified);
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "Aab");
        vim_keys(&mut app, "\u{1b}");
        vim_keys(&mut app, "Acd");
        vim_keys(&mut app, "\u{1b}");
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
        let mut app = open_vim("undo-branch", "ab\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "Aab");
        vim_keys(&mut app, "\u{1b}");
        undo_times(&mut app, 3);
        assert_eq!(app.active_buffer().text, "ab\n");
        assert!(app.active_buffer().history.can_redo());
        vim_keys(&mut app, "Ax");
        vim_keys(&mut app, "\u{1b}");
        assert!(!app.active_buffer().history.can_redo());
        assert_eq!(app.active_buffer().text, "abx\n");
    }

    #[test]
    fn undo_restores_the_cursor_along_with_the_text() {
        let mut app = open_vim("undo-cursor", "abcdef\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "lll");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 3));
        // `c$` takes the rest of the line and drops into insert.
        vim_keys(&mut app, "c$");
        assert_eq!(app.active_buffer().text, "abc\n");
        assert_eq!(app.active_view().mode, Mode::Insert);
        vim_keys(&mut app, "\u{1b}");
        vim_keys(&mut app, "u");
        // The text and the caret both come back to before the change.
        assert_eq!(app.active_buffer().text, "abcdef\n");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 3));
    }

    #[test]
    fn the_history_is_per_buffer() {
        let first = temp_markdown("hist-a", "aaa\n");
        let second = temp_markdown("hist-b", "bbb\n");
        let mut app = App::open_many_with(&[first.clone(), second.clone()], Config::default())
            .expect("open both");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "Ac");
        vim_keys(&mut app, "\u{1b}");
        assert_eq!(app.active_buffer().text, "bbbc\n");
        // The other file's history was never touched.
        assert_eq!(app.buffers[0].text, "aaa\n");
        assert!(app.buffers[0].history.is_empty());
        vim_keys(&mut app, "u");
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
        app.set_mode(Mode::Insert);
        app.insert_char('X');
        assert!(app.active_buffer().modified);
        app.save_active();
        assert!(!app.active_buffer().modified);
        assert_eq!(std::fs::read_to_string(&path).expect("reread"), "Xbefore\n");
    }

    #[test]
    fn a_failed_write_keeps_the_buffer_dirty() {
        let mut app = open_vim("save-fail", "text\n");
        // Point the buffer at a path that cannot be written.
        app.buffers[0].path = std::env::temp_dir().join("emi-no-such-dir/x.md");
        app.set_mode(Mode::Insert);
        app.insert_char('Z');
        assert!(!app.save_active());
        // The edit is still there and still unsaved.
        assert_eq!(app.active_buffer().text, "Ztext\n");
        assert!(app.active_buffer().modified);
    }

    #[test]
    fn the_command_line_saves_and_quits() {
        let mut app = open_vim("cmd-w", "hello\n");
        app.set_mode(Mode::Normal);
        let quit = dispatch(&mut app, KeyCode::Char(':'), KeyModifiers::NONE, 20);
        assert!(!quit);
        dispatch(&mut app, KeyCode::Char('w'), KeyModifiers::NONE, 20);
        dispatch(&mut app, KeyCode::Enter, KeyModifiers::NONE, 20);
        assert!(!app.active_buffer().modified);
    }

    #[test]
    fn an_unknown_command_is_reported_not_run() {
        let mut app = open_vim("cmd-bad", "hello\n");
        dispatch(&mut app, KeyCode::Char(':'), KeyModifiers::NONE, 20);
        dispatch(&mut app, KeyCode::Char('z'), KeyModifiers::NONE, 20);
        dispatch(&mut app, KeyCode::Enter, KeyModifiers::NONE, 20);
        assert_eq!(app.status_message.as_deref(), Some("not a command"));
        assert!(app.command.is_none());
    }

    #[test]
    fn the_command_line_can_be_cancelled() {
        let mut app = open_vim("cmd-esc", "hello\n");
        dispatch(&mut app, KeyCode::Char(':'), KeyModifiers::NONE, 20);
        dispatch(&mut app, KeyCode::Char('w'), KeyModifiers::NONE, 20);
        dispatch(&mut app, KeyCode::Esc, KeyModifiers::NONE, 20);
        assert!(app.command.is_none());
        assert!(app.command_text.is_empty());
    }

    #[test]
    fn quitting_a_clean_workspace_leaves_immediately() {
        let mut app = open_vim("quit-clean", "hello\n");
        assert!(dispatch(
            &mut app,
            KeyCode::Char('q'),
            KeyModifiers::NONE,
            20
        ));
        assert!(!app.confirm_quit);
    }

    #[test]
    fn quitting_with_unsaved_edits_asks_first_and_names_the_files() {
        let mut app = open_vim("quit-dirty", "hello\n");
        app.set_mode(Mode::Insert);
        app.insert_char('X');
        app.set_mode(Mode::Reading);
        let quit = dispatch(&mut app, KeyCode::Char('q'), KeyModifiers::NONE, 20);
        assert!(!quit, "the first q must not leave with edits in memory");
        assert!(app.confirm_quit);
        assert_eq!(app.quit_names.len(), 1);
        assert!(app.quit_names[0].ends_with(".md"));
    }

    #[test]
    fn answering_the_quit_prompt_with_w_writes_and_leaves() {
        let mut app = open_vim("quit-write", "hello\n");
        let path = app.active_buffer().path.clone();
        app.set_mode(Mode::Insert);
        app.insert_char('X');
        app.set_mode(Mode::Reading);
        dispatch(&mut app, KeyCode::Char('q'), KeyModifiers::NONE, 20);
        let quit = dispatch(&mut app, KeyCode::Char('w'), KeyModifiers::NONE, 20);
        assert!(quit);
        assert_eq!(std::fs::read_to_string(&path).expect("reread"), "Xhello\n");
        assert!(!app.any_modified());
    }

    #[test]
    fn answering_the_quit_prompt_with_q_leaves_without_writing() {
        let mut app = open_vim("quit-anyway", "hello\n");
        let path = app.active_buffer().path.clone();
        app.set_mode(Mode::Insert);
        app.insert_char('X');
        app.set_mode(Mode::Reading);
        dispatch(&mut app, KeyCode::Char('q'), KeyModifiers::NONE, 20);
        let quit = dispatch(&mut app, KeyCode::Char('q'), KeyModifiers::NONE, 20);
        assert!(quit);
        // The file still holds what it held before the session.
        assert_eq!(std::fs::read_to_string(&path).expect("reread"), "hello\n");
    }

    #[test]
    fn cancelling_the_quit_prompt_stays_in_the_session() {
        let mut app = open_vim("quit-cancel", "hello\n");
        app.set_mode(Mode::Insert);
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
        app.set_mode(Mode::Normal);
        // Edit only the second file.
        app.select_view(1);
        vim_keys(&mut app, "AX");
        vim_keys(&mut app, "\u{1b}");
        app.set_mode(Mode::Reading);
        dispatch(&mut app, KeyCode::Char('q'), KeyModifiers::NONE, 20);
        assert_eq!(app.quit_names.len(), 1);
        dispatch(&mut app, KeyCode::Char('w'), KeyModifiers::NONE, 20);
        assert_eq!(std::fs::read_to_string(&second).expect("reread"), "bbbX\n");
    }

    #[test]
    fn the_command_line_copies_the_rendered_document() {
        let mut app = open_vim("copy-render", "# Title\n\nA paragraph of prose.\n");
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
        // The same text, carrying SGR sequences for the heading's color.
        assert!(ansi.contains("\x1b["), "got {ansi:?}");
        assert!(ansi.contains("Title"), "got {ansi:?}");

        run(&mut app, "copy source");
        let source = app.clipboard_text().expect("copied").to_string();
        assert_eq!(source, "# Title\n\nA paragraph of prose.\n");
    }

    #[test]
    fn copy_source_keeps_the_raw_markup() {
        let mut app = open_vim("copy-src", "# Title\n\n- [ ] task\n");
        app.copy_source();
        assert_eq!(
            app.clipboard_text(),
            Some("# Title\n\n- [ ] task\n"),
            "the raw source is what a paste back into the file needs"
        );
    }

    #[test]
    fn yanking_a_line_and_pasting_it_duplicates_the_line() {
        let mut app = open_vim("yank-line", "alpha\nbeta\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "yy");
        assert_eq!(app.clipboard_text(), Some("alpha\n"));
        // `p` puts the yanked text after the cursor.
        vim_keys(&mut app, "p");
        assert_eq!(app.active_buffer().text, "alpha\nalpha\nbeta\n");
    }

    #[test]
    fn pasting_before_the_cursor_puts_the_text_first() {
        let mut app = open_vim("paste-before", "ab\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "x");
        assert_eq!(app.active_buffer().text, "b\n");
        // Put something in the clipboard: nothing is in it yet, and `P`
        // falls back to the system clipboard, which a test machine may not
        // have.
        app.copy_text("b", "test");
        app.clipboard_linewise = false;
        vim_keys(&mut app, "P");
        assert_eq!(app.active_buffer().text, "bb\n");
    }

    #[test]
    fn yanking_a_word_takes_it_with_its_trailing_space() {
        let mut app = open_vim("yank-word", "foo bar baz\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "yw");
        assert_eq!(app.clipboard_text(), Some("foo "));
        // The text is untouched: a yank is not a delete.
        assert_eq!(app.active_buffer().text, "foo bar baz\n");
    }

    #[test]
    fn visual_yank_copies_the_selection_and_keeps_the_text() {
        let mut app = open_vim("yank-visual", "hello world\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "v");
        vim_keys(&mut app, "llll");
        vim_keys(&mut app, "y");
        assert_eq!(app.clipboard_text(), Some("hello"));
        assert_eq!(app.active_buffer().text, "hello world\n");
        // Yank leaves visual mode.
        assert_eq!(app.active_view().mode, Mode::Normal);
    }

    #[test]
    fn paste_is_one_undoable_step_even_with_newlines() {
        let mut app = open_vim("paste-undo", "end\n");
        app.set_mode(Mode::Normal);
        app.copy_text("one\ntwo\n", "test");
        app.clipboard_linewise = false;
        vim_keys(&mut app, "P");
        assert_eq!(app.active_buffer().text, "one\ntwo\nend\n");
        undo_times(&mut app, 1);
        assert_eq!(app.active_buffer().text, "end\n");
    }

    #[test]
    fn copying_a_selection_falls_back_to_the_line_when_nothing_is_selected() {
        let mut app = open_vim("copy-line", "first\nsecond\n");
        app.set_mode(Mode::Normal);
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
        let mut app = open_vim("task-scrolled", "- [ ] first\n- [ ] second\n- [ ] third\n");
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
        let mut app = open_vim("task-one-step", "- [ ] task\n");
        app.toggle_visible_task();
        // Undo comes from the editor, not the reader, so ask for it directly.
        app.undo();
        assert_eq!(app.active_buffer().text, "- [ ] task\n");
        app.redo();
        assert_eq!(app.active_buffer().text, "- [x] task\n");
    }

    #[test]
    fn the_reader_renders_the_toggled_box_immediately() {
        let mut app = open_vim("task-render", "- [ ] task\n");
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
        // The source layout is built with that width, so the tab is drawn
        // across eight cells rather than one.
        let row_text: String = app
            .active_view()
            .source_layout
            .rows
            .iter()
            .skip(1)
            .flat_map(|row| row.spans.iter())
            .map(|span| span.text.as_str())
            .collect();
        assert_eq!(row_text, "        indented");
        // The caret's display column accounts for it too.
        app.set_mode(Mode::Insert);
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
        // And `z` still toggles this one view.
        dispatch(&mut app, KeyCode::Char('z'), KeyModifiers::NONE, 20);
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
    fn the_palette_opens_showing_every_command() {
        let mut app = open_vim("palette", "# Title\n");
        app.open_palette();
        let palette = app.palette.as_ref().expect("open");
        assert_eq!(palette.query, "");
        assert_eq!(palette.matches.len(), Command::table().len());
        assert_eq!(palette.selection, 0);
        assert_eq!(app.palette_command(), Some(Command::Save));
    }

    #[test]
    fn typing_filters_the_palette_by_name_and_description() {
        let mut app = open_vim("palette-filter", "# Title\n");
        app.open_palette();
        // By name. Name matches rank ahead of description matches, so the two
        // commands literally called "save*" come first even though other
        // descriptions also contain the letters.
        for ch in "save".chars() {
            dispatch(&mut app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
        let names: Vec<&str> = app
            .palette
            .as_ref()
            .expect("open")
            .matches
            .iter()
            .map(|index| Command::table()[*index].name)
            .collect();
        assert_eq!(&names[..2], &["save", "save-all"]);
        // By description: "checkbox" appears only in a description.
        app.palette = Some(PaletteState::new());
        for ch in "checkbox".chars() {
            dispatch(&mut app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
        let found = app
            .palette
            .as_ref()
            .expect("open")
            .matches
            .iter()
            .map(|index| Command::table()[*index].name)
            .collect::<Vec<_>>();
        assert_eq!(found, vec!["toggle-task"]);
    }

    #[test]
    fn a_query_matching_nothing_leaves_the_palette_empty_rather_than_guessing() {
        let mut app = open_vim("palette-empty", "# Title\n");
        app.open_palette();
        for ch in "zzzzz".chars() {
            dispatch(&mut app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
        assert!(app.palette.as_ref().expect("open").matches.is_empty());
        assert_eq!(app.palette_command(), None);
    }

    #[test]
    fn backspace_widens_the_filter_again() {
        let mut app = open_vim("palette-back", "# Title\n");
        app.open_palette();
        for ch in "sav".chars() {
            dispatch(&mut app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
        let narrow = app.palette.as_ref().expect("open").matches.len();
        dispatch(&mut app, KeyCode::Backspace, KeyModifiers::NONE, 20);
        let wider = app.palette.as_ref().expect("open").matches.len();
        assert!(wider > narrow, "{wider} should be wider than {narrow}");
    }

    #[test]
    fn the_palette_selection_wraps_at_both_ends() {
        let mut app = open_vim("palette-wrap", "# Title\n");
        app.open_palette();
        let len = app.palette.as_ref().expect("open").matches.len();
        dispatch(&mut app, KeyCode::Up, KeyModifiers::NONE, 20);
        assert_eq!(app.palette.as_ref().expect("open").selection, len - 1);
        dispatch(&mut app, KeyCode::Down, KeyModifiers::NONE, 20);
        assert_eq!(app.palette.as_ref().expect("open").selection, 0);
    }

    #[test]
    fn enter_runs_the_selected_command_and_closes() {
        let mut app = open_vim("palette-run", "# Title\n\nBody.\n");
        // "toggle-wrap" flips the focused view's wrap.
        app.open_palette();
        for ch in "wrap".chars() {
            dispatch(&mut app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
        assert_eq!(app.palette_command(), Some(Command::ToggleWrap));
        let before = app.active_view().wrap;
        dispatch(&mut app, KeyCode::Enter, KeyModifiers::NONE, 20);
        assert!(app.palette.is_none(), "the palette should close");
        assert_eq!(app.active_view().wrap, !before);
    }

    #[test]
    fn escape_closes_the_palette_without_running_anything() {
        let mut app = open_vim("palette-esc", "# Title\n");
        app.open_palette();
        for ch in "wrap".chars() {
            dispatch(&mut app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
        let before = app.active_view().wrap;
        dispatch(&mut app, KeyCode::Esc, KeyModifiers::NONE, 20);
        assert!(app.palette.is_none());
        assert_eq!(app.active_view().wrap, before);
    }

    #[test]
    fn a_palette_command_that_cannot_run_closes_instead_of_pretending() {
        let mut app = open_vim("palette-unavailable", "Just prose.\n");
        // Undo with nothing to undo, reached through the palette.
        assert!(!app.active_buffer().history.can_undo());
        app.open_palette();
        for ch in "undo".chars() {
            dispatch(&mut app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
        assert_eq!(app.palette_command(), Some(Command::Undo));
        dispatch(&mut app, KeyCode::Enter, KeyModifiers::NONE, 20);
        assert!(app.palette.is_none());
    }

    #[test]
    fn the_quit_command_raises_the_prompt_rather_than_leaving() {
        let mut app = open_vim("palette-quit", "# Title\n");
        app.set_mode(Mode::Insert);
        app.insert_char('X');
        app.set_mode(Mode::Reading);
        app.open_palette();
        for ch in "quit".chars() {
            dispatch(&mut app, KeyCode::Char(ch), KeyModifiers::NONE, 20);
        }
        assert_eq!(app.palette_command(), Some(Command::Quit));
        dispatch(&mut app, KeyCode::Enter, KeyModifiers::NONE, 20);
        assert!(app.palette.is_none());
        assert!(app.confirm_quit, "quitting with edits must still ask");
    }

    #[test]
    fn g_in_the_editor_is_the_last_line_and_a_count_names_a_line() {
        // No trailing newline: with one, the editor's last line is the
        // empty one after it, which is where `G` goes - the status line
        // counts it, so the motion does too.
        let mut app = open_vim("editor-G", "one\ntwo\nthree\nfour\nfive");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "G");
        let text = app.active_buffer().text.clone();
        assert_eq!(
            crate::core::edit::line_at(&text, app.active_view().cursor.line),
            "five"
        );
        vim_keys(&mut app, "3G");
        assert_eq!(app.active_view().cursor, Cursor::new(2, 0));
        vim_keys(&mut app, "1G");
        assert_eq!(app.active_view().cursor, Cursor::new(0, 0));
        vim_keys(&mut app, "99G");
        assert_eq!(
            crate::core::edit::line_at(&text, app.active_view().cursor.line),
            "five"
        );
        // The operators take the same reading: `d3G` from the top deletes
        // through line 3, and `dG` from line 2 deletes to the end.
        vim_keys(&mut app, "gg");
        vim_keys(&mut app, "d3G");
        // emi's line motions under an operator are characterwise, so this
        // deletes up to the start of line 3 rather than through it.
        assert!(
            app.active_buffer().text.starts_with("three"),
            "{:?}",
            app.active_buffer().text
        );
        let mut app = open_vim("editor-dG", "one\ntwo\nthree\nfour\nfive\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "j");
        vim_keys(&mut app, "dG");
        assert!(!app.active_buffer().text.contains("five"));
        assert!(app.active_buffer().text.starts_with("one\n"));
    }

    #[test]
    fn the_reader_has_gg_and_g_like_less_and_vim() {
        // Three places in the repo said the reader bound `G`, and it did not:
        // the key existed only in the editor's normal mode. Found by driving
        // the binary in a pty, where `G` on a long file left it at line 1.
        let text: String = (1..=80).map(|n| format!("line {n}\n\n")).collect();
        let mut app = open_vim("reader-gg-G", &text);
        let height = 20;
        vim_keys(&mut app, "G");
        let bottom = app.max_scroll(height);
        assert!(bottom > 0, "the fixture must be taller than the screen");
        assert_eq!(app.active_view().scroll, bottom, "G goes to the end");
        // A `g` followed by anything but `g` cancels and swallows the key.
        vim_keys(&mut app, "gx");
        assert_eq!(app.active_view().scroll, bottom, "gx does nothing");
        assert!(
            app.active_view().pending.is_empty(),
            "the prefix is cleared"
        );
        vim_keys(&mut app, "gg");
        assert_eq!(app.active_view().scroll, 0, "gg goes to the top");
        // `g` then Esc cancels the prefix without quitting.
        vim_keys(&mut app, "G");
        let quit = dispatch(&mut app, KeyCode::Char('g'), KeyModifiers::NONE, height);
        assert!(!quit);
        let quit = dispatch(&mut app, KeyCode::Esc, KeyModifiers::NONE, height);
        assert!(!quit, "Esc after g cancels the prefix, it does not quit");
        assert!(!app.confirm_quit);
        assert_eq!(app.active_view().scroll, bottom);
    }

    #[test]
    fn the_modeless_editor_pastes_its_own_copy_without_a_clipboard_helper() {
        // `Ctrl-C` then `Ctrl-V` in a pty with no helper said "no clipboard
        // available", while the vim keymap's `yy` then `p` worked, because
        // only the vim path fell back to the copy emi holds itself.
        let path = temp_markdown("modeless-paste", "first\nsecond\n");
        let mut app = App::open_with(&path, modeless_config()).expect("open");
        modeless_keys(&mut app, "e");
        app.copy_selection();
        app.move_cursor_vertical(1);
        assert!(app.paste_from(None), "emi's own copy is the fallback");
        assert_eq!(app.active_buffer().text, "first\nfirst\nsecond\n");
        // A system clipboard, when there is one, wins over the stale copy.
        // The cursor sits after the pasted line, at the start of "second".
        assert!(app.paste_from(Some("sys".to_string())));
        assert_eq!(app.active_buffer().text, "first\nfirst\nsyssecond\n");
    }

    #[test]
    fn the_modeless_editor_types_capitals() {
        // A terminal reports `X` as Char('X') with SHIFT. The modeless editor
        // had an arm that matched the modifier and did nothing with it, so
        // every capital letter typed there vanished. The vim insert path
        // never had the arm, which is why `jjlllX` in a pty showed its X
        // and `xXyZ1` showed `xy1`.
        let path = temp_markdown("modeless-caps", "line\n");
        let mut app = App::open_with(&path, modeless_config()).expect("open");
        modeless_keys(&mut app, "e");
        for (ch, modifiers) in [
            ('x', KeyModifiers::NONE),
            ('X', KeyModifiers::SHIFT),
            ('y', KeyModifiers::NONE),
            ('Z', KeyModifiers::SHIFT),
            ('!', KeyModifiers::SHIFT),
        ] {
            dispatch(&mut app, KeyCode::Char(ch), modifiers, 20);
        }
        assert_eq!(app.active_buffer().text, "xXyZ!line\n");
    }

    #[test]
    fn the_colon_line_runs_the_same_commands_as_the_palette() {
        let mut app = open_vim("parity-colon", "# Title\n");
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
            keys: Some(bindings(&[("normal", "j", "scroll-up")])),
            ..Config::default()
        };
        // `j` scrolls down by default.
        let mut plain = App::open_with(&path, Config::default()).expect("open");
        dispatch(&mut plain, KeyCode::Char('j'), KeyModifiers::NONE, 20);
        assert_eq!(plain.active_view().scroll, 1);
        // With the binding it scrolls up instead, so nothing moves.
        let mut app = App::open_with(&path, config).expect("open");
        dispatch(&mut app, KeyCode::Char('j'), KeyModifiers::NONE, 20);
        assert_eq!(app.active_view().scroll, 0);
    }

    #[test]
    fn the_two_modes_have_separate_bindings() {
        // Long enough that the viewport has somewhere to scroll to.
        let path = temp_markdown("bind-2", &"line\n".repeat(60));
        let config = Config {
            keys: Some(bindings(&[
                ("normal", "q", "top"),
                ("insert", "q", "bottom"),
            ])),
            ..Config::default()
        };
        let mut app = App::open_with(&path, config).expect("open");
        // While reading, `q` goes to the top rather than quitting.
        app.active_view_mut().scroll = 1;
        dispatch(&mut app, KeyCode::Char('q'), KeyModifiers::NONE, 20);
        assert_eq!(app.active_view().scroll, 0);

        // While typing, the same key means something else again.
        app.set_mode(Mode::Insert);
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
            keys: Some(bindings(&[("normal", "w", "bottom")])),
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
            keys: Some(bindings(&[("normal", "Ctrl-B", "stats")])),
            ..Config::default()
        };
        let mut app = App::open_with(&path, config).expect("open");
        dispatch(&mut app, KeyCode::Char('b'), KeyModifiers::CONTROL, 20);
        assert!(app.stats_open, "the binding should have opened stats");
        assert!(
            app.browser.is_none(),
            "the built-in browser must not also run"
        );
    }

    #[test]
    fn a_binding_naming_an_unknown_command_is_ignored_rather_than_fatal() {
        // The config was valid when it was written; a command may have been
        // renamed since. That is not a reason to refuse to start.
        let path = temp_markdown("bind-5", "# Title\n");
        let config = Config {
            keys: Some(bindings(&[("normal", "j", "no-such-command")])),
            ..Config::default()
        };
        let mut app = App::open_with(&path, config).expect("open");
        // Falls through to the built-in key.
        dispatch(&mut app, KeyCode::Char('j'), KeyModifiers::NONE, 20);
        assert_eq!(app.active_view().scroll, 1);
    }

    #[test]
    fn a_config_file_with_an_unusable_key_is_rejected_at_load() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[keys.normal]\nqq = \"save\"\n").expect("write");
        let err = config::load_from(&path).expect_err("should reject");
        let message = err.to_string();
        assert!(message.contains("keys.normal"), "{message}");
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
        assert_eq!(resolved.normal.len(), 2);
        assert_eq!(resolved.insert.len(), 1);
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
            let table = if *mode == "insert" {
                &mut built.insert
            } else {
                &mut built.normal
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
        app.set_mode(Mode::Insert);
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

        dispatch(&mut app, KeyCode::Char('M'), KeyModifiers::NONE, 20);
        assert_eq!(
            app.status_message.as_deref(),
            Some("first -> one.png (1/2)")
        );

        dispatch(&mut app, KeyCode::Char('M'), KeyModifiers::NONE, 20);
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
        dispatch(&mut app, KeyCode::Char('M'), KeyModifiers::NONE, 20);
        assert_eq!(
            app.status_message.as_deref(),
            Some("first -> one.png (1/2)")
        );
    }

    #[test]
    fn m_says_so_when_there_are_no_images() {
        let (mut app, _path) = open_one("image-none", "Just prose.\n");
        app.relayout_view(0, 40);
        dispatch(&mut app, KeyCode::Char('M'), KeyModifiers::NONE, 20);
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

        dispatch(&mut app, KeyCode::Char('F'), KeyModifiers::NONE, 20);
        assert_eq!(
            app.active_view().scroll,
            expected,
            "F goes to the definition"
        );

        dispatch(&mut app, KeyCode::Char('F'), KeyModifiers::NONE, 20);
        assert_eq!(app.active_view().scroll, 0, "F goes back to the reference");
    }

    #[test]
    fn pane_layout_is_the_render_while_reading_and_the_source_while_editing() {
        // The whole reader shipped for five milestones painting raw source,
        // because the draw loop asked `mode != Mode::Normal` instead of
        // `mode.is_edit()`. The golden screens could not catch it: they call
        // `paint` with a layout they chose themselves, so they only ever
        // proved the renderer right, never that the app shows it.
        let path = temp_markdown("pane-layout", "# Title\n\nSome **bold** prose.\n");
        let mut app = App::open(&path).expect("open");

        let reading = layout_text(app.active_view().pane_layout());
        assert!(
            reading.contains(&"Title".to_string()),
            "reading shows the render: {reading:?}"
        );
        assert!(
            !reading.iter().any(|row| row.contains('#')),
            "reading must not show markup: {reading:?}"
        );

        for mode in [Mode::Normal, Mode::Insert, Mode::Visual] {
            app.set_mode(mode);
            let editing = layout_text(app.active_view().pane_layout());
            assert!(
                editing.contains(&"# Title".to_string()),
                "{mode:?} shows the source verbatim: {editing:?}"
            );
            assert!(
                editing.contains(&"Some **bold** prose.".to_string()),
                "{mode:?} keeps the markup: {editing:?}"
            );
        }

        // And back again, so leaving the editor restores the rendered view.
        app.set_mode(Mode::Reading);
        assert!(layout_text(app.active_view().pane_layout()).contains(&"Title".to_string()));
    }

    #[test]
    fn a_restored_session_focuses_the_window_that_had_focus() {
        // Two views on one file: the mapping from saved view to restored view
        // is the only thing that can tell them apart, so a restore that
        // matched on the file would always land on the first of them.
        let only = temp_markdown("sess-focus", "# One\n\nalpha\n\nbeta\n");
        let mut app = App::open(&only).expect("open");
        app.split(SplitMode::SameView);
        assert_eq!(app.views.len(), 2);
        // A split leaves focus where it was, so move into the new pane; the
        // point of the test is that focus comes back to whichever pane had it.
        app.focus_window(1);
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
    fn a_half_typed_operator_does_nothing_until_its_motion_arrives() {
        let mut app = open_vim("pending", "alpha\nbeta\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "d");
        assert_eq!(app.active_view().pending.operator, Some('d'));
        assert!(app.active_buffer().text.starts_with("alpha"));
        vim_keys(&mut app, "d");
        assert!(app.active_view().pending.is_empty());
        assert_eq!(app.active_buffer().text, "beta\n");
    }

    #[test]
    fn an_unbound_motion_cancels_the_pending_operator() {
        let mut app = open_vim("pending-cancel", "alpha\n");
        app.set_mode(Mode::Normal);
        vim_keys(&mut app, "dQ");
        // Q is not a motion, so the operator is dropped and nothing is deleted.
        assert!(app.active_view().pending.is_empty());
        assert_eq!(app.active_buffer().text, "alpha\n");
    }

    #[test]
    fn the_editor_toggles_between_the_reader_and_the_editor() {
        let (mut app, _path) = open_one("toggle", "# Title\n\nBody text.\n");
        assert!(!app.is_editing());
        app.toggle_mode();
        // Asking to edit this file drops straight into typing.
        assert!(app.is_editing());
        assert_eq!(app.active_view().mode, Mode::Insert);
        app.toggle_mode();
        assert!(!app.is_editing());
        assert_eq!(app.active_view().mode, Mode::Reading);
    }

    #[test]
    fn typing_lands_in_the_buffer_and_marks_it_modified() {
        let (mut app, path) = open_one("typing", "ab");
        app.set_mode(Mode::Insert);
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
        app.set_mode(Mode::Insert);
        app.apply_edit(|text, cursor| crate::core::edit::insert_text(text, cursor, "# New\n\n"));
        // While the editor has the file, nothing has rendered the edit: the
        // editor paints the source, and rendering on every keystroke cost
        // 52ms a character on a large file.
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
        app.set_mode(Mode::Insert);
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
        lone.set_mode(Mode::Insert);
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
        app.set_mode(Mode::Insert);
        app.move_cursor_line_start();
        app.backspace();
        assert_eq!(app.active_buffer().text, "abc");
        assert!(!app.active_buffer().modified);
    }

    #[test]
    fn editing_keeps_the_source_layout_in_step_with_the_text() {
        let (mut app, _path) = open_one("sourcelayout", "one\ntwo");
        app.set_mode(Mode::Insert);
        app.move_cursor_vertical(1);
        app.insert_newline();
        // A third line now exists, and the editor's layout has a row for it.
        // The newline pushed "two" down, so the cursor rests on the new blank
        // line at index 1, which is now line index 2.
        let view = app.active_view();
        assert_eq!(view.source_layout.rows.len(), 3);
        assert_eq!(view.cursor, Cursor::new(2, 0));
        assert_eq!(app.active_buffer().text, "one\n\ntwo");
    }

    #[test]
    fn the_status_line_reports_the_cursor_and_the_dirty_flag() {
        let (mut app, _path) = open_one("status", "alpha\nbeta");
        app.set_mode(Mode::Insert);
        app.move_cursor_vertical(1);
        app.move_cursor_right();
        let clean = app.edit_status();
        assert_eq!(clean.line, 2);
        assert_eq!(clean.col, 2);
        assert_eq!(clean.total_lines, 2);
        assert_eq!(clean.line_width, 5);
        assert_eq!(clean.mode, "INSERT");
        assert!(!clean.modified);

        app.insert_char('!');
        let dirty = app.edit_status();
        assert!(dirty.modified);
        assert_eq!(dirty.col, 3);
        assert_eq!(dirty.mode, "INSERT");
    }

    #[test]
    fn entering_the_editor_continues_from_where_the_reader_sat() {
        let (mut app, _path) = open_one("anchor", "# One\n\npara\n\n# Two\n\nmore\n");
        // Scroll the reader down two rendered rows before dropping in.
        app.active_view_mut().scroll = 2;
        app.set_mode(Mode::Insert);
        // The top rendered row carries a source line; the cursor follows it.
        let expected = app.active_view().layout.rows[2].source_line - 1;
        assert_eq!(app.active_view().cursor, Cursor::new(expected, 0));
        assert_eq!(app.active_view().scroll, expected);
    }

    #[test]
    fn switching_back_to_normal_leaves_the_edits_in_place() {
        let (mut app, _path) = open_one("survive", "# Title\n");
        app.set_mode(Mode::Insert);
        app.insert_char('x');
        app.set_mode(Mode::Normal);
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
    fn focus_cycles_through_visible_windows_only() {
        let a = temp_markdown("a", "# A\n");
        let mut app = App::open(&a).expect("open a");
        app.split(SplitMode::Split(crate::window::Direction::SideBySide));
        app.focus_window(1);
        assert_eq!(app.active, 1);
        app.focus_window(1);
        assert_eq!(app.active, 0, "wraps around");
        app.focus_window(-1);
        assert_eq!(app.active, 1);
        let _ = std::fs::remove_file(a);
    }

    #[test]
    fn closing_a_window_focuses_a_survivor() {
        let a = temp_markdown("a", "# A\n");
        let mut app = App::open(&a).expect("open a");
        app.split(SplitMode::Split(crate::window::Direction::Stacked));
        app.focus_window(1);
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
        app.focus_window(1);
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
    fn browser_descends_into_directories_and_opens_files() {
        let root = temp_tree(&["a.md", "sub/b.md", "notes.txt"]);
        let mut app = App::open(&root.join("a.md")).expect("open a");
        app.open_browser();
        // Entries: "sub" (dir) then "a.md" (markdown); notes.txt is filtered out.
        let entries = app.browser.as_ref().unwrap().entries.clone();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_dir && entries[0].name == "sub");
        assert!(!entries[1].is_dir && entries[1].name == "a.md");

        app.browser_move(1);
        assert_eq!(app.browser.as_ref().unwrap().selection, 1);
        app.browser_activate();
        assert!(app.browser.is_none(), "opening a file closes the browser");
        assert_eq!(app.buffers.len(), 1, "a.md was already open");

        // Reopen the browser, descend into `sub`, then climb back out.
        app.open_browser();
        app.browser_activate();
        assert!(app.browser.as_ref().unwrap().dir.ends_with("sub"));
        app.browser_up();
        assert_eq!(app.browser.as_ref().unwrap().dir, root);
        assert_eq!(
            app.browser.as_ref().unwrap().selection,
            0,
            "the directory we came from stays selected"
        );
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

    #[test]
    fn broken_internal_links_appear_as_diagnostics() {
        let root = temp_tree(&["a.md", "b.md"]);
        std::fs::write(
            root.join("a.md"),
            "# A\n\n[there](b.md) and [nowhere](gone.md).\n",
        )
        .expect("write");
        let app = App::open(&root.join("a.md")).expect("open a");
        let found: Vec<(usize, String)> = app
            .active_buffer()
            .diagnostics
            .iter()
            .map(|diag| (diag.line, diag.message.clone()))
            .collect();
        assert_eq!(found, vec![(3, "broken link: gone.md".to_string())]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn wikilinks_and_external_urls_are_not_broken_link_diagnostics() {
        let root = temp_tree(&["a.md", "Deep Note.md"]);
        std::fs::write(
            root.join("a.md"),
            "# A\n\n[[deep note]] and <https://example.com>\n",
        )
        .expect("write");
        let app = App::open(&root.join("a.md")).expect("open a");
        assert!(
            app.active_buffer().diagnostics.is_empty(),
            "found {:?}",
            app.active_buffer().diagnostics
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn creating_a_missing_target_clears_its_diagnostic() {
        let root = temp_tree(&["a.md"]);
        std::fs::write(root.join("a.md"), "# A\n\n[[Brand New]]\n").expect("write");
        let mut app = App::open(&root.join("a.md")).expect("open a");
        assert_eq!(app.active_buffer().diagnostics.len(), 1);

        app.open_links();
        app.follow_link(super::SplitMode::SameView);
        app.confirm_create_file();

        assert_eq!(
            app.buffers[0].diagnostics.len(),
            0,
            "the target now exists, so the link resolves"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

//! The application shell: argument handling, the multi-buffer workspace, and
//! the event loop that owns the terminal.
//!
//! A [`Buffer`] is a file plus its parsed render and diagnostics. A [`View`] is
//! a pane onto one buffer with its own scroll, wrap, collapse and search state.
//! Milestone 3 opens one view per buffer (tabs); the window tree that adds
//! splits sits on top of the same view state.

use std::io;
use std::path::{Path, PathBuf};

use crossterm::event::{self, Event, KeyCode, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;

use crate::core::clipboard;
use crate::core::diag::{self, Diagnostic};
use crate::core::edit::{self, Cursor};
use crate::core::files::{self, Entry};
use crate::core::layout::Layout;
use crate::core::links::{self, Resolution};
use crate::core::md;
use crate::core::model::{LinkEntry, RenderedDoc, Role};
use crate::core::replace::{self, Occurrence};
use crate::core::search::{self, SearchMatch};
use crate::core::stats::{self, ReadingStats};
use crate::ui::{
    EditStatus, Theme, paint, paint_browser, paint_cursor, paint_diagnostics, paint_list_overlay,
    paint_outline, paint_picker, paint_prompt, paint_stats, paint_status, paint_status_edit,
    paint_tabs,
};
use crate::window::{Axis, Direction, Grow, Window};

/// What the program should do, derived from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgsAction {
    Version,
    Usage,
    Open(Vec<PathBuf>),
}

pub fn resolve_args(args: &[String]) -> ArgsAction {
    match args {
        [] => ArgsAction::Usage,
        [flag] if flag == "--version" || flag == "-V" => ArgsAction::Version,
        paths if paths.iter().any(|a| a.starts_with('-')) => ArgsAction::Usage,
        paths => ArgsAction::Open(paths.iter().map(PathBuf::from).collect()),
    }
}

pub fn usage() -> &'static str {
    "\
emi - read and write markdown in the terminal

Usage: emi [file.md ...]

Options:
  -V, --version  print the version

Keys (reading mode):
  j/k, arrows, PgUp/PgDn, Home/End  scroll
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
  z                              toggle soft wrap
  o                              toggle the outline panel
  [  ]                           previous / next heading
  /                              search in this file
  f                              collapse / expand frontmatter
  S                              reading stats
  D                              problems (diagnostics)
  q/Esc                          quit
"
}

/// The in-file search state.
#[derive(Debug, Clone, Default)]
pub struct SearchState {
    pub open: bool,
    pub query: String,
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

/// Which editing mode a view is in.
///
/// The mode is per view, not per buffer: a buffer open in two windows gives
/// each window its own cursor and mode, the way panes in a normal editor do.
/// Milestone 4 task 2 layers the two keymaps over this; the mode itself is the
/// mechanism the toggle moves between.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Navigating the rendered document.
    #[default]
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
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
        }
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
    /// Set once an edit touches the buffer, cleared by a save. The rendered
    /// view is always derived from `text`, never from disk, so this is the
    /// only record that the two have diverged.
    pub modified: bool,
}

impl Buffer {
    pub fn open(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        let doc = md::render(&text);
        let diagnostics = diag::scan(&text);
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        Ok(Self {
            path: path.to_path_buf(),
            key,
            text,
            doc,
            diagnostics,
            modified: false,
        })
    }

    /// Re-read the file from disk and re-render it, keeping the path identity.
    pub fn reload(&mut self) -> Result<(), String> {
        let text = std::fs::read_to_string(&self.path)
            .map_err(|err| format!("cannot read {}: {err}", self.path.display()))?;
        self.doc = md::render(&text);
        self.diagnostics = diag::scan(&text);
        self.text = text;
        Ok(())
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
    /// Editing mode of this view. `Normal` is the rendered reader.
    pub mode: Mode,
    /// The editing cursor: a 0-based line and char column in the source.
    pub cursor: Cursor,
    /// The column vertical motion is aiming for, so moving down a short line
    /// and back up returns to where the cursor started.
    pub goal_col: usize,
    /// The anchor of a visual-mode selection.
    pub anchor: Option<Cursor>,
    layout_width: usize,
}

impl View {
    fn new(buffer: usize, doc: &RenderedDoc, width: usize) -> Self {
        let width = width.max(1);
        Self {
            buffer,
            scroll: 0,
            x_scroll: 0,
            wrap: true,
            frontmatter_collapsed: false,
            search: SearchState::default(),
            layout: Layout::build(doc, width, true, false),
            source_layout: Layout::build(&edit::source_doc(""), width, false, false),
            mode: Mode::Normal,
            cursor: Cursor::default(),
            goal_col: 0,
            anchor: None,
            layout_width: width,
        }
    }

    /// Rebuild the layout for a new content width, if it changed.
    ///
    /// `source` is the buffer's raw text, taken verbatim: the editor must show
    /// and edit exactly the bytes on disk. It deliberately does not come from
    /// `doc.source_lines`, which strips `\r` and drops a trailing empty line,
    /// so a round-trip through it would rewrite CRLF files and eat the final
    /// newline.
    fn relayout(&mut self, doc: &RenderedDoc, source: &str, width: usize) {
        let width = width.max(1);
        if self.layout_width == width {
            return;
        }
        self.layout_width = width;
        self.layout = Layout::build(doc, width, self.wrap, self.frontmatter_collapsed);
        self.source_layout = Layout::build(&edit::source_doc(source), width, false, false);
    }

    /// Drop the cached layout so the next relayout rebuilds at the new width.
    fn invalidate_layout(&mut self) {
        self.layout_width = 0;
    }

    /// The content width this view's layout was last built for.
    pub fn layout_width(&self) -> usize {
        self.layout_width
    }
}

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
    /// Transient feedback shown in the focused window until the next key.
    pub status_message: Option<String>,
    pub outline_open: bool,
    pub outline_selection: usize,
    pub stats_open: bool,
    pub stats: ReadingStats,
    pub diag_open: bool,
    pub diag_selection: usize,
}

impl App {
    pub fn open(path: &Path) -> Result<Self, String> {
        let buffer = Buffer::open(path)?;
        let view = View::new(0, &buffer.doc, 80);
        let root = std::fs::canonicalize(path)
            .ok()
            .and_then(|resolved| resolved.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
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
            outline_open: false,
            outline_selection: 0,
            stats_open: false,
            stats: ReadingStats {
                words: 0,
                chars: 0,
                lines: 0,
                read_minutes: 0,
            },
            diag_open: false,
            diag_selection: 0,
        })
        .map(|mut app| {
            app.rebuild_diagnostics();
            app
        })
    }

    /// Open several files from the command line. The first must open; a later
    /// file that fails to read is skipped rather than aborting the session.
    pub fn open_many(paths: &[PathBuf]) -> Result<Self, String> {
        let Some(first) = paths.first() else {
            return Err("no file given".to_string());
        };
        let mut app = Self::open(first)?;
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
        let view = View::new(buffer_index, &self.buffers[buffer_index].doc, width);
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
        let view = View::new(buffer_index, &self.buffers[buffer_index].doc, width);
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
        let buffer = Buffer::open(path)?;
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

    fn next_view(&mut self) {
        if !self.views.is_empty() {
            self.select_view((self.active + 1) % self.views.len());
        }
    }

    fn prev_view(&mut self) {
        if !self.views.is_empty() {
            self.select_view((self.active + self.views.len() - 1) % self.views.len());
        }
    }

    /// Open a second window onto the active buffer (a split). The focused
    /// window keeps the active view; the new view gets the same buffer and
    /// viewport properties but a clean scroll.
    fn split_active(&mut self, direction: Direction) {
        let active = self.active;
        let buffer_index = self.views[active].buffer;
        let width = self.views[active].layout_width();
        let view_index = self.views.len();
        let view = View::new(buffer_index, &self.buffers[buffer_index].doc, width);
        self.views.push(view);
        self.tree.split(active, direction, view_index);
    }

    /// Move focus to the next (`dir = 1`) or previous (`dir = -1`) visible
    /// window in tree order.
    fn focus_window(&mut self, dir: i32) {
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
    fn close_other_windows(&mut self) {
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

    fn equalize_windows(&mut self) {
        self.tree.equalize();
    }

    /// Rebuild a view's layout for a new content width, if it changed.
    fn relayout_view(&mut self, index: usize, width: usize) {
        let width = width.max(1);
        if self.views[index].layout_width == width {
            return;
        }
        let buffer_index = self.views[index].buffer;
        let source = self.buffers[buffer_index].text.clone();
        self.views[index].relayout(&self.buffers[buffer_index].doc, &source, width);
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

    fn scroll_up(&mut self) {
        self.active_view_mut().scroll = self.active_view().scroll.saturating_sub(1);
    }

    fn scroll_down(&mut self) {
        self.active_view_mut().scroll = self.active_view().scroll.saturating_add(1);
    }

    fn scroll_up_by(&mut self, amount: usize) {
        self.active_view_mut().scroll = self.active_view().scroll.saturating_sub(amount);
    }

    fn scroll_down_by(&mut self, amount: usize) {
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

    /// Jump to the previous (`dir < 0`) or next (`dir > 0`) heading relative
    /// to the current scroll position.
    fn step_heading(&mut self, dir: i32) {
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

    fn open_search(&mut self) {
        let view = self.active_view_mut();
        view.search.open = true;
        view.search.query.clear();
        view.search.matches.clear();
        view.search.cursor = 0;
    }

    fn refresh_search(&mut self) {
        let buffer_index = self.views[self.active].buffer;
        let query = self.views[self.active].search.query.clone();
        let matches = search::find_in_lines(&query, &self.buffers[buffer_index].doc.source_lines);
        let view = self.active_view_mut();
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

    fn open_stats(&mut self) {
        let buffer_index = self.views[self.active].buffer;
        self.stats = stats::compute(&self.buffers[buffer_index].text);
        self.stats_open = true;
    }

    fn open_diagnostics(&mut self) {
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

    fn open_browser(&mut self) {
        let dir = self
            .active_buffer()
            .path
            .parent()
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

    fn open_picker(&mut self) {
        let all = files::scan_markdown(&self.root);
        self.picker = Some(PickerState {
            query: String::new(),
            results: all.clone(),
            all,
            selection: 0,
        });
    }

    fn refresh_picker(&mut self) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let candidates: Vec<String> = picker
            .all
            .iter()
            .map(|path| path.display().to_string())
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

    fn open_file_search(&mut self) {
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

    fn open_replace(&mut self) {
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
        let root = self.root.clone();
        for buffer in &mut self.buffers {
            let mut diagnostics = diag::scan(&buffer.text);
            diagnostics.extend(diag::broken_links(&buffer.path, &root, &buffer.doc.links));
            buffer.diagnostics = diagnostics;
        }
    }

    // -- editing ----------------------------------------------------------------

    /// Move the focused view into `mode`. Both layouts already exist, so the
    /// toggle itself touches nothing; only the painter's choice changes.
    ///
    /// Entering the editor from the reader drops the cursor on the source line
    /// the reader has at the top of its viewport, so typing continues from
    /// where the reader was looking instead of jumping to the first line.
    pub fn set_mode(&mut self, mode: Mode) {
        let was_normal = self.active_view().mode == Mode::Normal;
        if was_normal && mode != Mode::Normal {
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
        self.active_view_mut().mode = mode;
        self.active_view_mut().anchor = None;
        self.clamp_cursor();
    }

    /// Flip between the rendered reader and the source editor.
    pub fn toggle_mode(&mut self) {
        let mode = self.active_view().mode;
        let next = match mode {
            Mode::Normal => Mode::Insert,
            Mode::Insert | Mode::Visual => Mode::Normal,
        };
        self.set_mode(next);
    }

    /// Whether the focused view is showing the source editor rather than the
    /// rendered document.
    pub fn is_editing(&self) -> bool {
        self.active_view().mode != Mode::Normal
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
        let root = self.root.clone();
        let path = self.buffers[buffer_index].path.clone();
        {
            let buffer = &mut self.buffers[buffer_index];
            buffer.doc = md::render(&buffer.text);
            let mut diagnostics = diag::scan(&buffer.text);
            diagnostics.extend(diag::broken_links(&path, &root, &buffer.doc.links));
            buffer.diagnostics = diagnostics;
        }
        let source = self.buffers[buffer_index].text.clone();
        for view in self
            .views
            .iter_mut()
            .filter(|view| view.buffer == buffer_index)
        {
            let width = view.layout_width.max(1);
            view.source_layout = Layout::build(&edit::source_doc(&source), width, false, false);
            // The rendered layout is now stale; the next relayout rebuilds it
            // from the new document.
            view.invalidate_layout();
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
        let text = self.buffers[buffer_index].text.clone();
        let cursor = self.views[index].cursor;
        let (text, cursor) = f(&text, cursor);
        if text == self.buffers[buffer_index].text {
            return;
        }
        self.buffers[buffer_index].text = text;
        self.buffers[buffer_index].modified = true;
        self.rederive_buffer(buffer_index);
        self.views[index].cursor = cursor;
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
        let view = self.active_view_mut();
        let row = view.cursor.line;
        if row < view.scroll {
            view.scroll = row;
        } else if row >= view.scroll.saturating_add(view_height) {
            view.scroll = row + 1 - view_height;
        }
        let col = view.cursor.col;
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

    fn open_links(&mut self) {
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
        let current = self.active_buffer().path.clone();
        let root = self.root.clone();
        self.links_open = false;
        match links::resolve(&current, &root, &link.target) {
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

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("(unnamed)")
        .to_string()
}

/// Run the full-screen reader, returning only when the user quits.
pub fn run(app: &mut App) -> io::Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let theme = Theme;
    let result = run_loop(&mut terminal, app, &theme);

    // Restore the terminal even if something in the loop failed.
    let mut stdout = io::stdout();
    let _ = execute!(stdout, LeaveAlternateScreen);
    let _ = disable_raw_mode();
    result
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
        let leaf_rects = app.tree.rects(tree_area);

        let active_view_index = app.active;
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
        let edit_statuses: Vec<EditStatus> = (0..app.views.len())
            .map(|index| app.edit_status_for(index))
            .collect();
        let active = app.active;
        let active_area = leaf_rects
            .iter()
            .find(|(view, _)| *view == active)
            .map(|(_, area)| *area)
            .unwrap_or(tree_area);
        let active_content_h = active_area.height.saturating_sub(1) as usize;
        let tab_names = app.tab_names();
        let search_query: Option<String> = {
            let view = app.active_view();
            if view.search.open && !view.search.query.is_empty() {
                Some(view.search.query.clone())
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
                let editing = view.mode != Mode::Normal;
                let layout = if editing {
                    &view.source_layout
                } else {
                    &view.layout
                };
                paint(
                    layout,
                    theme,
                    content_area,
                    view.scroll,
                    view.x_scroll,
                    search_query.as_deref(),
                    frame.buffer_mut(),
                    None,
                );
                if editing {
                    let row = view.cursor.line.saturating_sub(view.scroll);
                    let col = view.cursor.col.saturating_sub(view.x_scroll);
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
                let shown = if active_view.search.matches.is_empty() {
                    active_view.search.query.clone()
                } else {
                    format!(
                        "{}  ({}/{})",
                        active_view.search.query,
                        active_view.search.cursor + 1,
                        active_view.search.matches.len()
                    )
                };
                paint_prompt(theme, prompt_area, &shown, frame.buffer_mut(), None);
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

            // A pending creation prompt sits over whatever else is shown.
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
            Event::Resize(..) => {}
            _ => {}
        }
    }
    Ok(())
}

/// Route a key to the active mode. Returns `true` when the app should quit.
fn dispatch(app: &mut App, key: KeyCode, modifiers: KeyModifiers, height: usize) -> bool {
    if app.confirm_create.is_some() || app.confirm_replace {
        return dispatch_confirm(app, key);
    }
    // The editor owns every key while it is up: `/` types a slash rather than
    // opening search, and a pending confirm still wins over it.
    if app.is_editing() {
        return dispatch_edit(app, key, modifiers);
    }
    if app.active_view().search.open {
        return dispatch_search(app, key, modifiers);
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
    dispatch_document(app, key, modifiers, height)
}

/// Keys while the focused view is in the source editor.
///
/// This is the mechanism's key handling: enough to type and navigate. Milestone
/// 4 task 2 layers the full vim and modeless keymaps over it.
fn dispatch_edit(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    match key {
        KeyCode::Esc => app.set_mode(Mode::Normal),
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
            let _ = ch; // unbound control chords do nothing in the editor yet
        }
        KeyCode::Char(ch) => app.insert_char(ch),
        _ => {}
    }
    false
}

/// The file-creation and replace-all confirmation: `y`/Enter applies,
/// anything else cancels.
fn dispatch_confirm(app: &mut App, key: KeyCode) -> bool {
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
    if modifiers.contains(KeyModifiers::CONTROL) {
        match key {
            KeyCode::Char('w') => app.want_window_cmd = true,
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
        KeyCode::Char('q') | KeyCode::Esc => return true,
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
        KeyCode::Char('R') => app.open_replace(),
        // Enter the source editor. Vim's `i`; the full keymap lands with task 2.
        KeyCode::Char('i') => app.set_mode(Mode::Insert),
        KeyCode::Tab => app.next_view(),
        KeyCode::BackTab => app.prev_view(),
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
            app.split_active(Direction::Stacked);
            false
        }
        KeyCode::Char('v') => {
            app.split_active(Direction::SideBySide);
            false
        }
        KeyCode::Char('q') => app.close_active(),
        KeyCode::Char('o') => {
            app.close_other_windows();
            false
        }
        KeyCode::Char('=') => {
            app.equalize_windows();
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
    use super::Mode;
    use super::resolve_args;
    use crate::core::edit::Cursor;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn version_flag_wins() {
        assert_eq!(resolve_args(&["--version".into()]), ArgsAction::Version);
        assert_eq!(resolve_args(&["-V".into()]), ArgsAction::Version);
    }

    #[test]
    fn no_args_is_usage() {
        assert_eq!(resolve_args(&[]), ArgsAction::Usage);
        assert_eq!(resolve_args(&["--help".into()]), ArgsAction::Usage);
    }

    #[test]
    fn paths_are_an_open() {
        assert_eq!(
            resolve_args(&["notes.md".into()]),
            ArgsAction::Open(vec!["notes.md".into()])
        );
        assert_eq!(
            resolve_args(&["a.md".into(), "b.md".into()]),
            ArgsAction::Open(vec!["a.md".into(), "b.md".into()])
        );
    }

    fn temp_markdown(tag: &str, body: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("emi-test-{}-{tag}-{n}.md", std::process::id()));
        std::fs::write(&path, body).expect("write temp markdown");
        path
    }

    fn open_one(tag: &str, body: &str) -> (App, PathBuf) {
        let path = temp_markdown(tag, body);
        let app = App::open(&path).expect("open app");
        (app, path)
    }

    #[test]
    fn the_editor_toggles_between_normal_and_insert() {
        let (mut app, _path) = open_one("toggle", "# Title\n\nBody text.\n");
        assert!(!app.is_editing());
        app.toggle_mode();
        assert!(app.is_editing());
        assert_eq!(app.active_view().mode, Mode::Insert);
        app.toggle_mode();
        assert!(!app.is_editing());
        assert_eq!(app.active_view().mode, Mode::Normal);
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
        let (mut app, _path) = open_one("rederive", "# Old\n\nbody\n");
        app.set_mode(Mode::Insert);
        app.apply_edit(|text, cursor| crate::core::edit::insert_text(text, cursor, "# New\n\n"));
        // The parsed document now holds both headings; the disk copy never
        // entered the picture.
        let doc = &app.active_buffer().doc;
        let headings: Vec<&str> = doc.headings.iter().map(|h| h.text.as_str()).collect();
        assert_eq!(headings, vec!["New", "Old"]);
        assert_eq!(app.active_buffer().text, "# New\n\n# Old\n\nbody\n");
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
        app.split_active(crate::window::Direction::Stacked);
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
        app.split_active(crate::window::Direction::SideBySide);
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
        app.split_active(crate::window::Direction::Stacked);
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
        app.split_active(crate::window::Direction::Stacked);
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
        app.split_active(crate::window::Direction::Stacked);
        // views: 0=a, 1=b, 2=b; focus view 1 (b).
        app.select_view(1);
        app.close_other_windows();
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

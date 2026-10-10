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

use crate::core::diag::{self, Diagnostic};
use crate::core::layout::Layout;
use crate::core::md;
use crate::core::model::RenderedDoc;
use crate::core::search::{self, SearchMatch};
use crate::core::stats::{self, ReadingStats};
use crate::ui::{
    Theme, paint, paint_diagnostics, paint_outline, paint_prompt, paint_stats, paint_status,
    paint_tabs,
};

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
  Ctrl-W                         close tab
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

/// A file loaded into the workspace: its path, canonical identity, raw text,
/// parsed render and diagnostics. Viewing state lives on [`View`].
pub struct Buffer {
    pub path: PathBuf,
    /// Canonical path used to detect that a file is already open.
    pub key: PathBuf,
    pub text: String,
    pub doc: RenderedDoc,
    pub diagnostics: Vec<Diagnostic>,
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
        })
    }
}

/// A pane onto a buffer: its viewport, wrapping and collapse choices, and
/// search state. The [`Layout`] is the buffer's render laid out at this view's
/// width.
pub struct View {
    pub buffer: usize,
    pub scroll: usize,
    pub x_scroll: usize,
    pub wrap: bool,
    pub frontmatter_collapsed: bool,
    pub search: SearchState,
    pub layout: Layout,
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
            layout_width: width,
        }
    }

    /// Rebuild the layout for a new content width, if it changed.
    fn relayout(&mut self, doc: &RenderedDoc, width: usize) {
        let width = width.max(1);
        if self.layout_width == width {
            return;
        }
        self.layout_width = width;
        self.layout = Layout::build(doc, width, self.wrap, self.frontmatter_collapsed);
    }

    /// Drop the cached layout so the next relayout rebuilds at the new width.
    fn invalidate_layout(&mut self) {
        self.layout_width = 0;
    }
}

/// The full reader state: open buffers, the views onto them, and the active
/// view. Overlays (outline, stats, diagnostics) belong to the whole workspace.
pub struct App {
    pub buffers: Vec<Buffer>,
    pub views: Vec<View>,
    /// Index of the active view in `views`.
    pub active: usize,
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
        Ok(Self {
            buffers: vec![buffer],
            views: vec![view],
            active: 0,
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

    /// The file names of every open buffer, for the tab bar.
    pub fn tab_names(&self) -> Vec<String> {
        self.buffers
            .iter()
            .map(|buffer| file_name(&buffer.path))
            .collect()
    }

    /// Open `path` into the workspace and make it active. If the file is
    /// already open, switch to the view showing it instead of duplicating it.
    pub fn open_path(&mut self, path: &Path, width: usize) -> Result<usize, String> {
        let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(buffer_index) = self.buffers.iter().position(|buffer| buffer.key == key) {
            if let Some(view_index) = self
                .views
                .iter()
                .position(|view| view.buffer == buffer_index)
            {
                self.active = view_index;
            }
            return Ok(buffer_index);
        }
        let buffer = Buffer::open(path)?;
        self.buffers.push(buffer);
        let buffer_index = self.buffers.len() - 1;
        let view = View::new(buffer_index, &self.buffers[buffer_index].doc, width);
        self.views.push(view);
        self.active = self.views.len() - 1;
        Ok(buffer_index)
    }

    /// Close the active view. Returns `true` when that was the last view, so
    /// the caller should quit.
    pub fn close_active(&mut self) -> bool {
        if self.views.is_empty() {
            return true;
        }
        let removed_buffer = self.views[self.active].buffer;
        self.views.remove(self.active);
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
        if self.active >= self.views.len() {
            self.active = self.views.len() - 1;
        }
        false
    }

    fn next_view(&mut self) {
        if !self.views.is_empty() {
            self.active = (self.active + 1) % self.views.len();
        }
    }

    fn prev_view(&mut self) {
        if !self.views.is_empty() {
            self.active = (self.active + self.views.len() - 1) % self.views.len();
        }
    }

    fn select_view(&mut self, index: usize) {
        if index < self.views.len() {
            self.active = index;
        }
    }

    /// Rebuild the active view's layout for a content-area width (the drawn
    /// panel may be narrower than the terminal when the outline is open).
    fn relayout(&mut self, width: usize) {
        let width = width.max(1);
        let index = self.active;
        if self.views[index].layout_width == width {
            return;
        }
        let buffer_index = self.views[index].buffer;
        self.views[index].relayout(&self.buffers[buffer_index].doc, width);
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

    pub fn clamp_scroll(&mut self, view_height: usize) {
        let max = self.max_scroll(view_height);
        let scroll = &mut self.active_view_mut().scroll;
        *scroll = (*scroll).min(max);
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

/// Height of the tab bar and the status line; the rest is the document body.
const TAB_HEIGHT: usize = 1;
const STATUS_HEIGHT: usize = 1;

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    theme: &Theme,
) -> io::Result<()> {
    loop {
        let size = terminal.size()?;
        let width = size.width as usize;
        let height = size.height as usize;
        let body_height = height.saturating_sub(TAB_HEIGHT + STATUS_HEIGHT);
        let panel_w = if app.outline_open {
            (width / 4).clamp(12, 40)
        } else {
            0
        };
        let content_w = width.saturating_sub(panel_w).max(1);
        app.relayout(content_w);
        app.clamp_scroll(body_height);
        let tab_names = app.tab_names();
        let active = app.active;
        let search_query: Option<String> = {
            let view = app.active_view();
            if view.search.open && !view.search.query.is_empty() {
                Some(view.search.query.clone())
            } else {
                None
            }
        };

        let view = app.active_view();
        let buffer = app.active_buffer();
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

            let body = Rect::new(0, TAB_HEIGHT as u16, size.width, body_height as u16);
            if app.outline_open {
                let panel_area =
                    Rect::new(0, TAB_HEIGHT as u16, panel_w as u16, body_height as u16);
                let doc_area = Rect::new(
                    panel_w as u16,
                    TAB_HEIGHT as u16,
                    content_w as u16,
                    body_height as u16,
                );
                paint_outline(
                    theme,
                    panel_area,
                    &buffer.doc.headings,
                    app.outline_selection,
                    "Outline",
                    frame.buffer_mut(),
                    None,
                );
                paint(
                    &view.layout,
                    theme,
                    doc_area,
                    view.scroll,
                    view.x_scroll,
                    search_query.as_deref(),
                    frame.buffer_mut(),
                    None,
                );
            } else {
                paint(
                    &view.layout,
                    theme,
                    body,
                    view.scroll,
                    view.x_scroll,
                    search_query.as_deref(),
                    frame.buffer_mut(),
                    None,
                );
            }

            if view.search.open {
                let prompt_area = Rect::new(
                    0,
                    (TAB_HEIGHT + body_height).saturating_sub(1) as u16,
                    size.width,
                    1,
                );
                let shown = if view.search.matches.is_empty() {
                    view.search.query.clone()
                } else {
                    format!(
                        "{}  ({}/{})",
                        view.search.query,
                        view.search.cursor + 1,
                        view.search.matches.len()
                    )
                };
                paint_prompt(theme, prompt_area, &shown, frame.buffer_mut(), None);
            } else if app.diag_open {
                paint_diagnostics(
                    theme,
                    body,
                    &buffer.diagnostics,
                    app.diag_selection,
                    frame.buffer_mut(),
                    None,
                );
            } else if app.stats_open {
                paint_stats(
                    theme,
                    body,
                    &app.stats,
                    &buffer.path.display().to_string(),
                    frame.buffer_mut(),
                    None,
                );
            }

            let status_area = Rect::new(
                0,
                (height.saturating_sub(STATUS_HEIGHT)) as u16,
                size.width,
                1,
            );
            paint_status(
                &buffer.path,
                &view.layout,
                view.scroll,
                view.x_scroll,
                view.wrap,
                theme,
                status_area,
                frame.buffer_mut(),
            );
        })?;

        match event::read()? {
            Event::Key(key) => {
                if dispatch(app, key.code, key.modifiers, body_height) {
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
    if app.active_view().search.open {
        return dispatch_search(app, key, modifiers);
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
        if matches!(key, KeyCode::Char('w')) {
            return app.close_active();
        }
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

#[cfg(test)]
mod tests {
    use super::App;
    use super::ArgsAction;
    use super::resolve_args;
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
}

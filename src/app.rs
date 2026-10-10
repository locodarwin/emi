//! The application shell: argument handling, layout/view state, and the event
//! loop that owns the terminal.

use std::io;
use std::path::{Path, PathBuf};

use crossterm::event::{self, Event, KeyCode};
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
};

/// What the program should do, derived from the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgsAction {
    Version,
    Usage,
    Open(PathBuf),
}

pub fn resolve_args(args: &[String]) -> ArgsAction {
    match args {
        [] => ArgsAction::Usage,
        [flag] if flag == "--version" || flag == "-V" => ArgsAction::Version,
        [path] => ArgsAction::Open(PathBuf::from(path)),
        _ => ArgsAction::Usage,
    }
}

pub fn usage() -> &'static str {
    "\
emi - read and write markdown in the terminal

Usage: emi [file.md]

Options:
  -V, --version  print the version

Keys (reading mode):
  j/k, arrows, PgUp/PgDn, Home/End  scroll
  h/l                            pan horizontally (code, tables)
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

/// The full reader state for one document.
pub struct App {
    pub path: PathBuf,
    pub text: String,
    pub doc: RenderedDoc,
    pub diagnostics: Vec<Diagnostic>,
    pub layout: Layout,
    layout_width: usize,
    pub scroll: usize,
    pub x_scroll: usize,
    pub wrap: bool,
    pub outline_open: bool,
    pub outline_selection: usize,
    pub frontmatter_collapsed: bool,
    pub search: SearchState,
    pub stats_open: bool,
    pub stats: ReadingStats,
    pub diag_open: bool,
    pub diag_selection: usize,
}

impl App {
    pub fn open(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        let doc = md::render(&text);
        let diagnostics = diag::scan(&text);
        let layout = Layout::build(&doc, 1, true, false);
        let mut app = Self {
            path: path.to_path_buf(),
            text,
            doc,
            diagnostics,
            layout_width: 0,
            layout,
            scroll: 0,
            x_scroll: 0,
            wrap: true,
            outline_open: false,
            outline_selection: 0,
            frontmatter_collapsed: false,
            search: SearchState::default(),
            stats_open: false,
            stats: ReadingStats {
                words: 0,
                chars: 0,
                lines: 0,
                read_minutes: 0,
            },
            diag_open: false,
            diag_selection: 0,
        };
        app.relayout(80);
        Ok(app)
    }

    /// Rebuild the layout for a content-area width (the drawn panel width may
    /// be smaller than the terminal when the outline is open).
    fn relayout(&mut self, width: usize) {
        let width = width.max(1);
        if self.layout_width == width {
            return;
        }
        self.layout_width = width;
        self.layout = Layout::build(&self.doc, width, self.wrap, self.frontmatter_collapsed);
    }

    /// Drop the cached layout so the next draw rebuilds at the new width.
    fn invalidate_layout(&mut self) {
        self.layout_width = 0;
    }

    /// The largest representable scroll offset for a viewport of `height` rows.
    fn max_scroll(&self, view_height: usize) -> usize {
        self.layout.rows.len().saturating_sub(view_height.max(1))
    }

    pub fn clamp_scroll(&mut self, view_height: usize) {
        self.scroll = self.scroll.min(self.max_scroll(view_height));
    }

    fn scroll_up(&mut self) {
        self.scroll = self.scroll.saturating_sub(1);
    }

    fn scroll_down(&mut self) {
        self.scroll = self.scroll.saturating_add(1);
    }

    fn scroll_up_by(&mut self, amount: usize) {
        self.scroll = self.scroll.saturating_sub(amount);
    }

    fn scroll_down_by(&mut self, amount: usize) {
        self.scroll = self.scroll.saturating_add(amount);
    }

    // -- outline ------------------------------------------------------------

    fn jump_to_heading(&mut self, index: usize) {
        if let Some(heading) = self.doc.headings.get(index) {
            self.outline_selection = index;
            if let Some(display) = self.layout.display_row_for_logical(heading.row_index) {
                self.scroll = display;
            }
        }
    }

    /// Jump to the previous (`dir < 0`) or next (`dir > 0`) heading relative
    /// to the current scroll position.
    fn step_heading(&mut self, dir: i32) {
        if self.doc.headings.is_empty() {
            return;
        }
        let current = self.scroll;
        let candidates: Vec<usize> = self
            .doc
            .headings
            .iter()
            .enumerate()
            .filter_map(|(index, heading)| {
                let display = self.layout.display_row_for_logical(heading.row_index)?;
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
        self.search.open = true;
        self.search.query.clear();
        self.search.matches.clear();
        self.search.cursor = 0;
    }

    fn refresh_search(&mut self) {
        self.search.matches = search::find_in_lines(&self.search.query, &self.doc.source_lines);
        self.search.cursor = 0;
    }

    fn logical_for_source_line(&self, line: usize) -> Option<usize> {
        self.doc.rows.iter().position(|row| row.source_line == line)
    }

    fn jump_to_search_match(&mut self, index: usize) {
        let Some(match_) = self.search.matches.get(index) else {
            return;
        };
        if let Some(logical) = self.logical_for_source_line(match_.line)
            && let Some(display) = self.layout.display_row_for_logical(logical)
        {
            self.scroll = display;
        }
    }

    fn next_search_match(&mut self) {
        if self.search.matches.is_empty() {
            return;
        }
        self.search.cursor = (self.search.cursor + 1) % self.search.matches.len();
        self.jump_to_search_match(self.search.cursor);
    }

    // -- overlays -----------------------------------------------------------

    fn open_stats(&mut self) {
        self.stats = stats::compute(&self.text);
        self.stats_open = true;
    }

    fn open_diagnostics(&mut self) {
        self.diag_open = true;
        self.diag_selection = 0;
    }

    fn jump_to_diagnostic(&mut self) {
        if let Some(diag) = self.diagnostics.get(self.diag_selection) {
            self.diag_open = false;
            if let Some(display) = self.layout.display_row_for_source_line(diag.line) {
                self.scroll = display;
            }
        }
    }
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

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    theme: &Theme,
) -> io::Result<()> {
    loop {
        let size = terminal.size()?;
        let width = size.width as usize;
        let height = size.height.saturating_sub(1) as usize;
        let panel_w = if app.outline_open {
            (width / 4).clamp(12, 40)
        } else {
            0
        };
        let content_w = width.saturating_sub(panel_w).max(1);
        app.relayout(content_w);
        app.clamp_scroll(height);
        let status_area = Rect::new(0, height as u16, size.width, 1);
        let search_query: Option<String> = if app.search.open && !app.search.query.is_empty() {
            Some(app.search.query.clone())
        } else {
            None
        };

        terminal.draw(|frame| {
            if app.outline_open {
                let panel_area = Rect::new(0, 0, panel_w as u16, height as u16);
                let doc_area = Rect::new(panel_w as u16, 0, content_w as u16, height as u16);
                paint_outline(
                    theme,
                    panel_area,
                    &app.doc.headings,
                    app.outline_selection,
                    "Outline",
                    frame.buffer_mut(),
                    None,
                );
                paint(
                    &app.layout,
                    theme,
                    doc_area,
                    app.scroll,
                    app.x_scroll,
                    search_query.as_deref(),
                    frame.buffer_mut(),
                    None,
                );
            } else {
                let content = Rect::new(0, 0, size.width, height as u16);
                paint(
                    &app.layout,
                    theme,
                    content,
                    app.scroll,
                    app.x_scroll,
                    search_query.as_deref(),
                    frame.buffer_mut(),
                    None,
                );
            }
            if app.search.open {
                let prompt_area = Rect::new(0, height.saturating_sub(1) as u16, size.width, 1);
                let shown = if app.search.matches.is_empty() {
                    app.search.query.clone()
                } else {
                    format!(
                        "{}  ({}/{})",
                        app.search.query,
                        app.search.cursor + 1,
                        app.search.matches.len()
                    )
                };
                paint_prompt(theme, prompt_area, &shown, frame.buffer_mut(), None);
            } else if app.diag_open {
                let content = Rect::new(0, 0, size.width, height as u16);
                paint_diagnostics(
                    theme,
                    content,
                    &app.diagnostics,
                    app.diag_selection,
                    frame.buffer_mut(),
                    None,
                );
            } else if app.stats_open {
                let content = Rect::new(0, 0, size.width, height as u16);
                paint_stats(
                    theme,
                    content,
                    &app.stats,
                    &app.path.display().to_string(),
                    frame.buffer_mut(),
                    None,
                );
            }
            paint_status(
                &app.path,
                &app.layout,
                app.scroll,
                app.x_scroll,
                app.wrap,
                theme,
                status_area,
                frame.buffer_mut(),
            );
        })?;

        match event::read()? {
            Event::Key(key) => {
                if dispatch(app, key.code, height) {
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
fn dispatch(app: &mut App, key: KeyCode, height: usize) -> bool {
    if app.search.open {
        return dispatch_search(app, key);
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
    dispatch_document(app, key, height)
}

fn dispatch_search(app: &mut App, key: KeyCode) -> bool {
    match key {
        KeyCode::Char(c) if !c.is_control() => {
            app.search.query.push(c);
            app.refresh_search();
        }
        KeyCode::Backspace => {
            app.search.query.pop();
            app.refresh_search();
        }
        KeyCode::Enter => app.next_search_match(),
        KeyCode::Esc => {
            app.search.open = false;
            app.search.query.clear();
            app.search.matches.clear();
            app.search.cursor = 0;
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
            app.diag_selection =
                (app.diag_selection + 1).min(app.diagnostics.len().saturating_sub(1))
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.diag_selection = app.diag_selection.saturating_sub(1)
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
            app.outline_selection =
                (app.outline_selection + 1).min(app.doc.headings.len().saturating_sub(1))
        }
        KeyCode::Char('k') | KeyCode::Up => {
            app.outline_selection = app.outline_selection.saturating_sub(1)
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

fn dispatch_document(app: &mut App, key: KeyCode, height: usize) -> bool {
    match key {
        KeyCode::Char('q') | KeyCode::Esc => return true,
        KeyCode::Char('j') | KeyCode::Down => app.scroll_down(),
        KeyCode::Char('k') | KeyCode::Up => app.scroll_up(),
        KeyCode::PageDown => app.scroll_down_by(height),
        KeyCode::PageUp => app.scroll_up_by(height),
        KeyCode::Home => app.scroll = 0,
        KeyCode::End => app.scroll = app.max_scroll(height),
        KeyCode::Char('h') => app.x_scroll = app.x_scroll.saturating_sub(1),
        KeyCode::Char('l') => app.x_scroll = app.x_scroll.saturating_add(1),
        KeyCode::Char('z') => {
            app.wrap = !app.wrap;
            app.invalidate_layout();
        }
        KeyCode::Char('o') => app.outline_open = true,
        KeyCode::Char('/') => app.open_search(),
        KeyCode::Char('[') => app.step_heading(-1),
        KeyCode::Char(']') => app.step_heading(1),
        KeyCode::Char('f') => {
            app.frontmatter_collapsed = !app.frontmatter_collapsed;
            app.invalidate_layout();
        }
        KeyCode::Char('S') => app.open_stats(),
        KeyCode::Char('D') => app.open_diagnostics(),
        _ => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::ArgsAction;
    use super::resolve_args;

    #[test]
    fn version_flag_wins() {
        assert_eq!(resolve_args(&["--version".into()]), ArgsAction::Version);
        assert_eq!(resolve_args(&["-V".into()]), ArgsAction::Version);
    }

    #[test]
    fn no_args_is_usage() {
        assert_eq!(resolve_args(&[]), ArgsAction::Usage);
        assert_eq!(resolve_args(&["a".into(), "b".into()]), ArgsAction::Usage);
    }

    #[test]
    fn a_path_is_an_open() {
        assert_eq!(
            resolve_args(&["notes.md".into()]),
            ArgsAction::Open("notes.md".into())
        );
    }
}

//! The application shell: argument handling, scroll state, and the event loop
//! that owns the terminal.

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

use crate::core::md;
use crate::core::model::RenderedDoc;
use crate::ui::{Theme, paint, paint_status};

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
"
}

/// The full reader state for one document.
pub struct App {
    pub path: PathBuf,
    pub doc: RenderedDoc,
    pub scroll: usize,
}

impl App {
    pub fn open(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        let doc = md::render(&text);
        Ok(Self {
            path: path.to_path_buf(),
            doc,
            scroll: 0,
        })
    }

    /// The largest representable scroll offset for a viewport of `height` rows.
    pub fn max_scroll(&self, view_height: usize) -> usize {
        self.doc.rows.len().saturating_sub(view_height)
    }

    pub fn clamp_scroll(&mut self, view_height: usize) {
        self.scroll = self.scroll.min(self.max_scroll(view_height));
    }

    pub fn scroll_up(&mut self) {
        self.scroll_up_by(1);
    }

    pub fn scroll_down(&mut self) {
        self.scroll_down_by(1);
    }

    pub fn scroll_up_by(&mut self, amount: usize) {
        self.scroll = self.scroll.saturating_sub(amount);
    }

    pub fn scroll_down_by(&mut self, amount: usize) {
        self.scroll = self.scroll.saturating_add(amount);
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
        let height = size.height.saturating_sub(1);
        let content = Rect::new(0, 0, size.width, height);
        let status = Rect::new(0, height, size.width, 1);
        app.clamp_scroll(height as usize);

        terminal.draw(|frame| {
            paint(
                &app.doc,
                theme,
                content,
                app.scroll,
                frame.buffer_mut(),
                None,
            );
            paint_status(
                &app.path,
                &app.doc,
                app.scroll,
                theme,
                status,
                frame.buffer_mut(),
            );
        })?;

        match event::read()? {
            Event::Key(key) => match key.code {
                KeyCode::Char('q') | KeyCode::Esc => break,
                KeyCode::Char('j') | KeyCode::Down => app.scroll_down(),
                KeyCode::Char('k') | KeyCode::Up => app.scroll_up(),
                KeyCode::PageDown => app.scroll_down_by(height as usize),
                KeyCode::PageUp => app.scroll_up_by(height as usize),
                KeyCode::Home => app.scroll = 0,
                KeyCode::End => app.scroll = app.max_scroll(height as usize),
                _ => {}
            },
            Event::Resize(_, _) => {}
            _ => {}
        }
    }
    Ok(())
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

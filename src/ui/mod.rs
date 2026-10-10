//! The terminal-facing half: resolve semantic roles to concrete styles and
//! paint rendered rows into a ratatui buffer.
//!
//! Nothing here parses markdown. It takes a [`RenderedDoc`] produced by
//! [`crate::core::md`] plus a viewport offset and draws it.

use std::path::Path;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::core::model::{RenderedDoc, Role};

/// Resolves a semantic [`Role`] to a terminal style. The default theme is the
/// built-in look; milestone 5 adds user themes and a config file.
pub struct Theme;

impl Theme {
    pub fn style(&self, role: Role) -> Style {
        match role {
            Role::Plain => Style::default(),
            Role::Heading(_) => Style::default()
                .fg(Color::LightBlue)
                .add_modifier(Modifier::BOLD),
            Role::Emphasis => Style::default()
                .fg(Color::LightYellow)
                .add_modifier(Modifier::ITALIC),
            Role::Strong => Style::default()
                .fg(Color::LightYellow)
                .add_modifier(Modifier::BOLD),
            Role::InlineCode => Style::default().fg(Color::LightGreen),
            Role::CodeBlock => Style::default().fg(Color::LightGreen),
            Role::BlockQuote => Style::default().fg(Color::DarkGray),
            Role::ListBullet => Style::default().fg(Color::LightBlue),
            Role::ListNumber => Style::default().fg(Color::LightBlue),
            Role::Link => Style::default()
                .fg(Color::LightCyan)
                .add_modifier(Modifier::UNDERLINED),
            Role::ImagePlaceholder => Style::default().fg(Color::LightMagenta),
            Role::ThematicBreak => Style::default().fg(Color::DarkGray),
            Role::StatusLine => Style::default()
                .fg(Color::White)
                .bg(Color::Blue)
                .add_modifier(Modifier::BOLD),
        }
    }
}

/// Paint the visible slice of `doc` into `buf` within `area`.
///
/// `scroll` is the number of display rows to skip from the top. When `roles`
/// is provided, every cell it covers is tagged with its semantic role — this
/// is used by the golden-screen tests to lock styles without serializing
/// colors.
pub fn paint(
    doc: &RenderedDoc,
    theme: &Theme,
    area: Rect,
    scroll: usize,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    let width = area.width as usize;
    let height = area.height as usize;
    for y in 0..height {
        let abs = scroll.saturating_add(y);
        let Some(row) = doc.rows.get(abs) else {
            continue;
        };
        let mut x = 0usize;
        for span in &row.spans {
            let style = theme.style(span.role);
            for ch in span.text.chars() {
                if x >= width {
                    break;
                }
                let bx = area.x + x as u16;
                let by = area.y + y as u16;
                let cell = &mut buf[(bx, by)];
                cell.set_symbol(&ch.to_string());
                cell.set_style(style);
                if let Some(roles) = roles.as_mut() {
                    roles[y][x] = span.role;
                }
                x += 1;
            }
        }
    }
}

/// Paint the status line: file name, current source line, and scroll percent.
pub fn paint_status(
    path: &Path,
    doc: &RenderedDoc,
    scroll: usize,
    theme: &Theme,
    area: Rect,
    buf: &mut Buffer,
) {
    if area.width == 0 {
        return;
    }
    let style = theme.style(Role::StatusLine);
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("(unnamed)");
    let top_line = doc
        .rows
        .get(scroll)
        .map_or(doc.total_source_lines.max(1), |row| row.source_line);
    let total_rows = doc.rows.len().max(1);
    let max_scroll = doc.rows.len().saturating_sub(area.height as usize);
    let pct = scroll
        .saturating_mul(100)
        .checked_div(max_scroll)
        .unwrap_or(100);
    let text = format!("{name}  |  Ln {top_line}/{total_rows}  |  {pct}%");

    for x in area.x..area.x + area.width {
        buf[(x, area.y)].set_style(style);
    }
    buf.set_stringn(area.x, area.y, &text, area.width as usize, style);
}

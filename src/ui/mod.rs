//! The terminal-facing half: resolve semantic roles to concrete styles and
//! paint laid-out rows, the outline panel, search prompt, and overlays into a
//! ratatui buffer.
//!
//! Nothing here parses markdown. It takes a [`Layout`] produced by the core
//! layer plus viewport offsets and draws it.

use std::path::Path;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::core::diag::Diagnostic;
use crate::core::layout::Layout;
use crate::core::model::{HeadingEntry, RenderedDoc, Role};
use crate::core::stats::ReadingStats;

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
            Role::Strikethrough => Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::CROSSED_OUT),
            Role::TaskList => Style::default().fg(Color::LightCyan),
            Role::Frontmatter => Style::default()
                .fg(Color::DarkGray)
                .add_modifier(Modifier::ITALIC),
            Role::Table => Style::default().fg(Color::DarkGray),
            Role::TableHeader => Style::default()
                .fg(Color::LightCyan)
                .add_modifier(Modifier::BOLD),
            Role::Match => Style::default().bg(Color::Yellow).fg(Color::Black),
            Role::Prompt => Style::default().bg(Color::Blue).fg(Color::White),
            Role::OutlineItem => Style::default().fg(Color::LightBlue),
            Role::OutlineActive => Style::default()
                .bg(Color::Blue)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
            Role::Diagnostic => Style::default().fg(Color::LightRed),
            Role::Tab => Style::default().fg(Color::Gray),
            Role::TabActive => Style::default()
                .bg(Color::Blue)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
            Role::Picker => Style::default(),
            Role::PickerActive => Style::default()
                .bg(Color::Blue)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
            Role::BrowserDir => Style::default()
                .fg(Color::LightBlue)
                .add_modifier(Modifier::BOLD),
            Role::BrowserFile => Style::default().fg(Color::Gray),
            Role::BrowserActive => Style::default()
                .bg(Color::Blue)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
            Role::BrowserTitle => Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
            Role::LinkItem => Style::default().fg(Color::LightBlue),
            Role::LinkActive => Style::default()
                .bg(Color::Blue)
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
            Role::LinkTitle => Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
            Role::StatusLine => Style::default()
                .fg(Color::White)
                .bg(Color::Blue)
                .add_modifier(Modifier::BOLD),
            // Reverse video reads as a block cursor on any background.
            Role::Cursor => Style::default().add_modifier(Modifier::REVERSED),
            // A muted background so the selection reads as a band behind the
            // text without competing with the active overlay rows.
            Role::Selection => Style::default().bg(Color::Indexed(238)),
        }
    }
}

/// Paint the visible slice of `layout` into `buf` within `area`.
///
/// `scroll` is the number of display rows to skip from the top; `x_scroll` is
/// the horizontal pan applied to fixed rows (code, tables, rules). When
/// `query` is non-empty every occurrence in a drawn row is highlighted.
/// When `roles` is provided, every cell it covers is tagged with its semantic
/// role — this is used by the golden-screen tests to lock styles without
/// serializing colors.
#[allow(clippy::too_many_arguments)]
pub fn paint(
    layout: &Layout,
    theme: &Theme,
    area: Rect,
    scroll: usize,
    x_scroll: usize,
    query: Option<&str>,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    let width = area.width as usize;
    let height = area.height as usize;
    for y in 0..height {
        let abs = scroll.saturating_add(y);
        let Some(row) = layout.rows.get(abs) else {
            continue;
        };
        draw_row(
            row,
            theme,
            area,
            y,
            x_scroll,
            query,
            buf,
            roles.as_deref_mut(),
            width,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_row(
    row: &crate::core::layout::LayoutRow,
    theme: &Theme,
    area: Rect,
    y: usize,
    x_scroll: usize,
    query: Option<&str>,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
    width: usize,
) {
    let hits = query
        .filter(|query| !query.is_empty())
        .map(|query| find_match_ranges(&Layout::row_text(row), query))
        .unwrap_or_default();
    let mut x = 0usize;
    let mut gci = 0usize;
    'spans: for span in &row.spans {
        let style = theme.style(span.role);
        for ch in span.text.chars() {
            if row.fixed && x < x_scroll {
                x += 1;
                gci += 1;
                continue;
            }
            if x >= width {
                break 'spans;
            }
            let matched = hits.iter().any(|(start, end)| gci >= *start && gci < *end);
            let style = if matched {
                theme.style(Role::Match)
            } else {
                style
            };
            let bx = area.x + x as u16;
            let by = area.y + y as u16;
            let cell = &mut buf[(bx, by)];
            cell.set_symbol(&ch.to_string());
            cell.set_style(style);
            if let Some(roles) = roles.as_mut() {
                let col = area.x as usize + x;
                let row_index = area.y as usize + y;
                if let Some(cells) = roles.get_mut(row_index)
                    && let Some(slot) = cells.get_mut(col)
                {
                    *slot = if matched { Role::Match } else { span.role };
                }
            }
            x += 1;
            gci += 1;
        }
    }
}

/// Tag a range of absolute cells in the role grid, ignoring out-of-bounds
/// coordinates (painting may extend past the captured grid).
fn mark_row(roles: &mut Option<&mut Vec<Vec<Role>>>, y: usize, x0: usize, len: usize, role: Role) {
    if let Some(roles) = roles.as_mut()
        && let Some(cells) = roles.get_mut(y)
    {
        for x in x0..x0 + len {
            if let Some(slot) = cells.get_mut(x) {
                *slot = role;
            }
        }
    }
}

/// Case-insensitive char-range matches of `query` in `text`.
fn find_match_ranges(text: &str, query: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    if query_chars.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + query_chars.len() <= chars.len() {
        let matched = (0..query_chars.len()).all(|k| {
            chars[i + k].to_lowercase().collect::<String>()
                == query_chars[k].to_lowercase().collect::<String>()
        });
        if matched {
            out.push((i, i + query_chars.len()));
            i += query_chars.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Paint the top tab bar: one label per open view, the active one highlighted.
/// A middle dot separates tabs; the bar is clipped at the right edge.
pub fn paint_tabs(
    theme: &Theme,
    area: Rect,
    names: &[String],
    active: usize,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = area.width as usize;
    let bar_style = theme.style(Role::Tab);
    for x in 0..width {
        buf[(area.x + x as u16, area.y)].set_style(bar_style);
    }
    mark_row(
        &mut roles,
        area.y as usize,
        area.x as usize,
        width,
        Role::Tab,
    );

    let mut x = 0usize;
    for (i, name) in names.iter().enumerate() {
        if x >= width {
            break;
        }
        let is_active = i == active;
        let role = if is_active {
            Role::TabActive
        } else {
            Role::Tab
        };
        let style = theme.style(role);
        let label = format!(" {name} ");
        let label_len = label.chars().count();
        let take = label_len.min(width - x);
        let clipped: String = label.chars().take(take).collect();
        buf.set_stringn(area.x + x as u16, area.y, &clipped, take, style);
        mark_row(&mut roles, area.y as usize, area.x as usize + x, take, role);
        x += take;
        // Separator between tabs.
        if x < width && i + 1 < names.len() {
            buf.set_stringn(area.x + x as u16, area.y, "│", 1, bar_style);
            mark_row(
                &mut roles,
                area.y as usize,
                area.x as usize + x,
                1,
                Role::Tab,
            );
            x += 1;
        }
    }
}

/// Paint a title row plus a centered, clipped list of rows over a window
/// area. Each row carries its own role; the selected row uses `active_role`.
/// Shared by the file browser and the fuzzy picker overlays.
#[allow(clippy::too_many_arguments)]
pub fn paint_list_overlay(
    theme: &Theme,
    area: Rect,
    title: &str,
    title_role: Role,
    rows: &[(String, Role)],
    selection: usize,
    active_role: Role,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = area.width as usize;
    // Clear the overlay so it reads as a panel over the document.
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            buf[(x, y)].reset();
        }
    }
    buf.set_stringn(area.x, area.y, title, width, theme.style(title_role));
    mark_row(
        &mut roles,
        area.y as usize,
        area.x as usize,
        title.chars().count().min(width),
        title_role,
    );
    // Keep the selection visible by centering it on the list viewport.
    let list_height = (area.height.saturating_sub(1)) as usize;
    let visible_start = selection.saturating_sub(list_height / 2);
    for (offset, (index, (row, row_role))) in rows
        .iter()
        .enumerate()
        .skip(visible_start)
        .take(list_height)
        .enumerate()
    {
        let used_role = if index == selection {
            active_role
        } else {
            *row_role
        };
        let y = area.y + 1 + offset as u16;
        buf.set_stringn(area.x, y, row, width, theme.style(used_role));
        mark_row(
            &mut roles,
            y as usize,
            area.x as usize,
            row.chars().count().min(width),
            used_role,
        );
    }
}

/// The fuzzy file picker overlay: the query is the title row, matches follow.
#[allow(clippy::too_many_arguments)]
pub fn paint_picker(
    theme: &Theme,
    area: Rect,
    query: &str,
    hint: &str,
    rows: &[String],
    selection: usize,
    buf: &mut Buffer,
    roles: Option<&mut Vec<Vec<Role>>>,
) {
    let title = if query.is_empty() {
        hint.to_string()
    } else {
        query.to_string()
    };
    let pairs: Vec<(String, Role)> = rows.iter().map(|row| (row.clone(), Role::Picker)).collect();
    paint_list_overlay(
        theme,
        area,
        &title,
        Role::Prompt,
        &pairs,
        selection,
        Role::PickerActive,
        buf,
        roles,
    );
}

/// The file browser overlay: the current directory is the title row.
pub fn paint_browser(
    theme: &Theme,
    area: Rect,
    dir: &Path,
    rows: &[(String, Role)],
    selection: usize,
    buf: &mut Buffer,
    roles: Option<&mut Vec<Vec<Role>>>,
) {
    paint_list_overlay(
        theme,
        area,
        &dir.display().to_string(),
        Role::BrowserTitle,
        rows,
        selection,
        Role::BrowserActive,
        buf,
        roles,
    );
}

/// Paint the status line: file name, source line, page percent, scroll and
/// wrap state.
#[allow(clippy::too_many_arguments)]
pub fn paint_status(
    path: &Path,
    layout: &Layout,
    scroll: usize,
    x_scroll: usize,
    wrap: bool,
    modified: bool,
    focused: bool,
    theme: &Theme,
    area: Rect,
    buf: &mut Buffer,
) {
    if area.width == 0 {
        return;
    }
    let style = if focused {
        theme.style(Role::StatusLine)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("(unnamed)");
    let top_line = layout.rows.get(scroll).map_or(0, |row| row.source_line);
    let total_lines = layout
        .rows
        .iter()
        .map(|row| row.source_line)
        .max()
        .unwrap_or(0);
    let max_scroll = layout.rows.len().saturating_sub(area.height as usize);
    let pct = scroll
        .saturating_mul(100)
        .checked_div(max_scroll)
        .unwrap_or(100);
    let wrap_state = if wrap { "wrap" } else { "no wrap" };
    // The marker shows here too: leaving the editor with unsaved edits must
    // still say so, or the only warning appears while you are already editing.
    let dirty = if modified { "[+] " } else { "" };
    let mut text =
        format!("{dirty}{name}  |  Ln {top_line}/{total_lines}  |  {pct}%  |  {wrap_state}");
    if x_scroll > 0 {
        text.push_str(&format!("  |  x{x_scroll}"));
    }

    for x in area.x..area.x + area.width {
        buf[(x, area.y)].set_style(style);
    }
    buf.set_stringn(area.x, area.y, &text, area.width as usize, style);
}

/// What the editor's status line reports about the cursor, the mode and the
/// save state. Built by the app layer; the UI only formats it.
pub struct EditStatus {
    /// Display name of the keymap mode, e.g. `INSERT`.
    pub mode: &'static str,
    /// 1-based cursor line and column.
    pub line: usize,
    pub col: usize,
    /// 1-based count of lines in the buffer.
    pub total_lines: usize,
    /// Char width of the cursor's own line, shown after the column.
    pub line_width: usize,
    /// Whether the buffer holds edits not yet written to disk.
    pub modified: bool,
    /// The active horizontal pan, when the cursor is off the left edge.
    pub x_scroll: usize,
}

/// Paint the editor's status line: file, cursor position, mode and the
/// modified marker.
pub fn paint_status_edit(
    path: &Path,
    status: &EditStatus,
    focused: bool,
    theme: &Theme,
    area: Rect,
    buf: &mut Buffer,
) {
    if area.width == 0 {
        return;
    }
    let style = if focused {
        theme.style(Role::StatusLine)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("(unnamed)");
    let dirty = if status.modified { "[+] " } else { "" };
    let mut text = format!(
        "{dirty}{name}  |  Ln {}/{}  |  {}/{}  |  {}",
        status.line, status.total_lines, status.col, status.line_width, status.mode,
    );
    if status.x_scroll > 0 {
        text.push_str(&format!("  |  x{}", status.x_scroll));
    }

    for x in area.x..area.x + area.width {
        buf[(x, area.y)].set_style(style);
    }
    buf.set_stringn(area.x, area.y, &text, area.width as usize, style);
}

/// Paint the editor cursor over the cell at display row `row`, column `col`
/// within `area`.
///
/// The cell can legitimately sit one past the last character of a line, where
/// an insert-mode cursor rests, so the symbol is left as the blank the buffer
/// already holds and only the style is set. Coordinates are resolved against
/// `area` before indexing, per the absolute-coordinate rule for sub-area
/// painters.
pub fn paint_cursor(
    theme: &Theme,
    area: Rect,
    row: usize,
    col: usize,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if row >= area.height as usize || col >= area.width as usize {
        return;
    }
    let x = area.x + col as u16;
    let y = area.y + row as u16;
    let cell = &mut buf[(x, y)];
    cell.set_style(theme.style(Role::Cursor));
    if let Some(roles) = roles.as_mut()
        && let Some(cells) = roles.get_mut(y as usize)
        && let Some(slot) = cells.get_mut(x as usize)
    {
        *slot = Role::Cursor;
    }
}

/// Paint a visual-mode selection over the source rows.
///
/// `start` and `end` are `(line, column)` pairs in source coordinates; the
/// selection is inclusive of `end`, which is how a characterwise selection
/// behaves in vim. Rows are scrolled and panned like the rest of the editor,
/// so the highlight lines up with the text it covers.
#[allow(clippy::too_many_arguments)]
pub fn paint_selection(
    theme: &Theme,
    area: Rect,
    start: (usize, usize),
    end: (usize, usize),
    scroll: usize,
    x_scroll: usize,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    let (first, last) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    let style = theme.style(Role::Selection);
    for line in first.0..=last.0 {
        let Some(row) = line.checked_sub(scroll) else {
            continue;
        };
        if row >= area.height as usize {
            continue;
        }
        // The first and last rows start and stop at the selection's columns;
        // rows between them are covered whole.
        let from = if line == first.0 { first.1 } else { 0 };
        let to = if line == last.0 {
            last.1 + 1
        } else {
            area.width as usize
        };
        let from = from.saturating_sub(x_scroll);
        let to = to.saturating_sub(x_scroll);
        if from >= to || from >= area.width as usize {
            continue;
        }
        let to = to.min(area.width as usize);
        let y = area.y + row as u16;
        for x in (area.x + from as u16)..(area.x + to as u16) {
            buf[(x, y)].set_style(style);
        }
        mark_row(
            &mut roles,
            y as usize,
            area.x as usize + from,
            to - from,
            Role::Selection,
        );
    }
}

/// The rendered document as ANSI-coloured text, for copying out of emi and
/// pasting into another terminal.
///
/// Roles resolve through the same [`Theme`] the screen uses, so the clipboard
/// carries the colours the reader showed rather than a second opinion about
/// them. Each styled run is wrapped in its own SGR pair rather than tracking
/// state across the document, which keeps the output valid even when it is
/// pasted a line at a time.
pub fn ansi_document(doc: &RenderedDoc, theme: &Theme) -> String {
    let mut out = String::new();
    for (index, row) in doc.rows.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        for span in &row.spans {
            let codes = sgr(theme.style(span.role));
            if codes.is_empty() {
                out.push_str(&span.text);
            } else {
                out.push_str("\x1b[");
                out.push_str(&codes);
                out.push('m');
                out.push_str(&span.text);
                out.push_str("\x1b[0m");
            }
        }
    }
    out
}

/// SGR parameters for a style, or an empty string when it is the default.
///
/// Only the attributes the built-in theme actually uses are emitted; anything
/// else is skipped rather than guessed at, so an unstyled run costs no escapes.
fn sgr(style: Style) -> String {
    let mut codes: Vec<String> = Vec::new();
    if let Some(code) = style.fg.and_then(color_code) {
        codes.push(code);
    }
    if let Some(code) = style.bg.and_then(color_code) {
        codes.push(code);
    }
    for modifier in style.add_modifier.iter() {
        if let Some(code) = modifier_code(modifier) {
            codes.push(code.to_string());
        }
    }
    codes.join(";")
}

/// The SGR colour parameter for a ratatui colour.
fn color_code(color: Color) -> Option<String> {
    Some(match color {
        Color::Reset => "0".to_string(),
        Color::Black => "30".to_string(),
        Color::Red => "31".to_string(),
        Color::Green => "32".to_string(),
        Color::Yellow => "33".to_string(),
        Color::Blue => "34".to_string(),
        Color::Magenta => "35".to_string(),
        Color::Cyan => "36".to_string(),
        Color::Gray => "37".to_string(),
        Color::DarkGray => "90".to_string(),
        Color::LightRed => "91".to_string(),
        Color::LightGreen => "92".to_string(),
        Color::LightYellow => "93".to_string(),
        Color::LightBlue => "94".to_string(),
        Color::LightMagenta => "95".to_string(),
        Color::LightCyan => "96".to_string(),
        Color::White => "97".to_string(),
        Color::Indexed(index) => format!("38;5;{index}"),
        Color::Rgb(r, g, b) => format!("38;2;{r};{g};{b}"),
    })
}

/// The SGR parameter for a text modifier.
fn modifier_code(modifier: Modifier) -> Option<u16> {
    Some(match modifier {
        Modifier::BOLD => 1,
        Modifier::DIM => 2,
        Modifier::ITALIC => 3,
        Modifier::UNDERLINED => 4,
        Modifier::SLOW_BLINK => 5,
        Modifier::REVERSED => 7,
        Modifier::HIDDEN => 8,
        Modifier::CROSSED_OUT => 9,
        _ => return None,
    })
}

/// Paint the outline panel: a title bar plus the headings, indented by level,
/// with the selection kept visible.
pub fn paint_outline(
    theme: &Theme,
    area: Rect,
    headings: &[HeadingEntry],
    selection: usize,
    title: &str,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = area.width as usize;
    let height = area.height as usize;
    let title_style = theme.style(Role::Prompt);
    for x in 0..width {
        let bx = area.x + x as u16;
        let cell = &mut buf[(bx, area.y)];
        cell.set_style(title_style);
    }
    mark_row(
        &mut roles,
        area.y as usize,
        area.x as usize,
        width,
        Role::Prompt,
    );
    buf.set_stringn(area.x, area.y, title, width, title_style);

    if headings.is_empty() {
        return;
    }
    let avail = height.saturating_sub(1);
    if avail == 0 {
        return;
    }
    let selection = selection.min(headings.len() - 1);
    let start = selection
        .saturating_sub(avail - 1)
        .min(headings.len().saturating_sub(avail));
    for (i, heading) in headings.iter().enumerate().skip(start).take(avail) {
        let row_y = i - start;
        let indent = (heading.level as usize).saturating_sub(1) * 2;
        let indent_str = " ".repeat(indent.min(width));
        let max_text = width.saturating_sub(indent);
        let mut text = String::new();
        text.push_str(&indent_str);
        let clipped: String = heading.text.chars().take(max_text).collect();
        text.push_str(&clipped);
        let active = i == selection;
        let role = if active {
            Role::OutlineActive
        } else {
            Role::OutlineItem
        };
        let style = theme.style(role);
        for x in 0..width {
            buf[(area.x + x as u16, area.y + 1 + row_y as u16)].set_style(style);
        }
        buf.set_stringn(area.x, area.y + 1 + row_y as u16, &text, width, style);
        mark_row(
            &mut roles,
            area.y as usize + 1 + row_y,
            area.x as usize,
            width,
            role,
        );
    }
}

/// Paint the in-file search prompt bar.
pub fn paint_prompt(
    theme: &Theme,
    area: Rect,
    text: &str,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 {
        return;
    }
    let style = theme.style(Role::Prompt);
    let width = area.width as usize;
    for x in 0..width {
        buf[(area.x + x as u16, area.y)].set_style(style);
    }
    mark_row(
        &mut roles,
        area.y as usize,
        area.x as usize,
        width,
        Role::Prompt,
    );
    let shown = format!("/{text}");
    buf.set_stringn(area.x, area.y, &shown, width, style);
}

/// Paint the reading-stats overlay over the content area.
pub fn paint_stats(
    theme: &Theme,
    area: Rect,
    stats: &ReadingStats,
    name: &str,
    buf: &mut Buffer,
    roles: Option<&mut Vec<Vec<Role>>>,
) {
    let lines = [
        format!("Reading stats: {name}"),
        format!("Words: {}", stats.words),
        format!("Characters: {}", stats.chars),
        format!("Source lines: {}", stats.lines),
        format!("Reading time: ~{} min", stats.read_minutes),
    ];
    paint_overlay_lines(theme, area, &lines, buf, roles);
}

/// Paint the diagnostics overlay: one line per problem, selection active.
pub fn paint_diagnostics(
    theme: &Theme,
    area: Rect,
    diagnostics: &[Diagnostic],
    selection: usize,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    let lines: Vec<String> = diagnostics
        .iter()
        .map(|diag| format!("L{}: {}", diag.line, diag.message))
        .collect();
    let height = area.height as usize;
    let avail = height.saturating_sub(2);
    let selection = selection.min(diagnostics.len().saturating_sub(1));
    let start = selection
        .saturating_sub(avail.saturating_sub(1))
        .min(diagnostics.len().saturating_sub(avail));
    let width = area.width as usize;
    let title_style = theme.style(Role::StatusLine);
    buf.set_stringn(
        area.x,
        area.y,
        format!("Problems ({})", diagnostics.len()),
        area.width as usize,
        title_style,
    );
    mark_row(
        &mut roles,
        area.y as usize,
        area.x as usize,
        width,
        Role::StatusLine,
    );
    for (i, start_i) in (start..).enumerate().take(avail) {
        let Some(line) = lines.get(start_i) else {
            break;
        };
        let active = start_i == selection;
        let role = if active {
            Role::OutlineActive
        } else {
            Role::Diagnostic
        };
        let style = theme.style(role);
        let y = area.y + 2 + i as u16;
        for x in 0..width {
            buf[(area.x + x as u16, y)].set_style(style);
        }
        buf.set_stringn(area.x, y, line, area.width as usize, style);
        mark_row(
            &mut roles,
            area.y as usize + 2 + i,
            area.x as usize,
            width,
            role,
        );
    }
}

/// Stack simple text lines in an overlay starting at the top of `area`: the
/// first line is its title bar.
fn paint_overlay_lines(
    theme: &Theme,
    area: Rect,
    lines: &[String],
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = area.width as usize;
    for (i, line) in lines.iter().enumerate().take(area.height as usize) {
        let is_title = i == 0;
        let role = if is_title {
            Role::StatusLine
        } else {
            Role::Plain
        };
        let style = theme.style(role);
        let y = area.y + i as u16;
        mark_row(
            &mut roles,
            area.y as usize + i,
            area.x as usize,
            width,
            role,
        );
        buf.set_stringn(area.x, y, line, area.width as usize, style);
    }
}

#[cfg(test)]
mod tests {
    use super::{Theme, find_match_ranges};
    use crate::core::model::Role;
    use ratatui::style::{Color, Modifier};

    #[test]
    fn match_ranges_are_case_insensitive_and_non_overlapping() {
        let ranges = find_match_ranges("banana", "an");
        assert_eq!(ranges, vec![(1, 3), (3, 5)]);
    }

    #[test]
    fn no_query_yields_no_ranges() {
        assert!(find_match_ranges("text", "").is_empty());
        assert!(find_match_ranges("text", "zzz").is_empty());
    }

    #[test]
    fn matching_roles_resolve_to_styles() {
        let theme = Theme;
        assert_eq!(
            theme.style(Role::Match),
            ratatui::style::Style::default()
                .bg(Color::Yellow)
                .fg(Color::Black)
        );
        assert_eq!(theme.style(Role::Strikethrough).fg, Some(Color::DarkGray));
        assert!(
            theme
                .style(Role::Strong)
                .add_modifier
                .contains(Modifier::BOLD)
        );
        assert!(
            theme
                .style(Role::Heading(2))
                .add_modifier
                .contains(Modifier::BOLD)
        );
    }
}

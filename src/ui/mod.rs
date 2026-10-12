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
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::core::diag::Diagnostic;
use crate::core::layout::Layout;
use crate::core::model::{HeadingEntry, RenderedDoc, Role};
use crate::core::search::Pattern;
use crate::core::stats::ReadingStats;

pub mod kitty;
pub mod theme;

pub use theme::{Theme, css as export_css, detect_depth};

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
    query: Option<&Pattern>,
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
    query: Option<&Pattern>,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
    width: usize,
) {
    let hits = query
        .map(|query| query.char_ranges(&Layout::row_text(row)))
        .unwrap_or_default();
    // Three counters, and conflating any two of them has been a bug here:
    //
    // - `x` is the column in the row's own text.
    // - `col` is the column on the screen. It differs from `x` by the pan,
    //   and reading them as one made a panned row erase its head without
    //   ever reaching its tail.
    // - `gci` is the character index, which is what a search hit is measured
    //   in. A wide character is two columns and one character.
    let mut x = 0usize;
    let mut gci = 0usize;
    // The last cell a glyph was written to, for a combining mark to join.
    let mut last: Option<(u16, u16)> = None;
    let origin = if row.fixed { x_scroll } else { 0 };
    let y = area.y + y as u16;

    'spans: for span in &row.spans {
        let style = theme.style(span.role);
        // By grapheme cluster, not by character: a family emoji is one
        // cluster of several characters joined by ZWJ, and one glyph two
        // columns wide. Per character it was three glyphs and six columns,
        // and the width table said so too, since a ZWJ sequence has the
        // width of one emoji only when measured whole.
        for cluster in span.text.graphemes(true) {
            let n = cluster.chars().count();
            if cluster.chars().all(char::is_control) {
                // A control character has no width and no cell. The layout
                // expands tabs before a row gets here, so this is the
                // fallback for anything else: written into a cell, a control
                // character does whatever the terminal does with it, and
                // the width arithmetic has counted it as nothing.
                gci += n;
                continue;
            }
            let w = UnicodeWidthStr::width(cluster);
            if w == 0 {
                // A combining mark with nothing before it in this span is
                // part of the cell before it, not a cell of its own. With no
                // cell to join there is nothing a terminal could draw.
                if let Some(at) = last {
                    let cell = &mut buf[at];
                    let mut symbol = cell.symbol().to_string();
                    symbol.push_str(cluster);
                    cell.set_symbol(&symbol);
                }
                gci += n;
                continue;
            }

            let start = x;
            let here = gci;
            x += w;
            gci += n;

            if start + w <= origin {
                // Wholly behind the pan.
                continue;
            }

            let matched = hits.iter().any(|(from, to)| here < *to && here + n > *from);
            let style = if matched {
                theme.style(Role::Match)
            } else {
                style
            };

            if start < origin {
                // The pan cut this character in half. A terminal cannot draw
                // half a glyph, so its on-screen columns are blanked rather
                // than filled with something that is not what is there.
                let visible = (start + w - origin).min(width);
                for step in 0..visible {
                    buf[(area.x + step as u16, y)]
                        .set_symbol(" ")
                        .set_style(style);
                }
                mark_row(&mut roles, y as usize, area.x as usize, visible, span.role);
                continue;
            }

            let col = start - origin;
            // A wide glyph that would hang over the right edge is not drawn
            // at all: half of one is not a character, and the cell it would
            // spill into belongs to the pane next door.
            if col + w > width {
                break 'spans;
            }

            let at = (area.x + col as u16, y);
            let cell = &mut buf[at];
            cell.set_symbol(cluster);
            cell.set_style(style);
            // The columns a wide glyph covers have to be empty, or ratatui
            // emits them as writes of their own and the terminal, which has
            // already advanced two columns for the glyph, puts them somewhere
            // nobody asked for. This is what made a CJK line show one
            // character and stop.
            for step in 1..w {
                buf[(area.x + (col + step) as u16, y)]
                    .set_symbol("")
                    .set_style(style);
            }
            mark_row(
                &mut roles,
                y as usize,
                area.x as usize + col,
                w,
                if matched { Role::Match } else { span.role },
            );
            last = Some(at);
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

    for (index, start, len) in tab_spans(names, width) {
        let role = if index == active {
            Role::TabActive
        } else {
            Role::Tab
        };
        let label = format!(" {} ", names[index]);
        let clipped: String = label.chars().take(len).collect();
        buf.set_stringn(
            area.x + start as u16,
            area.y,
            &clipped,
            len,
            theme.style(role),
        );
        mark_row(
            &mut roles,
            area.y as usize,
            area.x as usize + start,
            len,
            role,
        );
        // Separator between tabs.
        let after = start + len;
        if after < width && index + 1 < names.len() {
            buf.set_stringn(area.x + after as u16, area.y, "\u{2502}", 1, bar_style);
            mark_row(
                &mut roles,
                area.y as usize,
                area.x as usize + after,
                1,
                Role::Tab,
            );
        }
    }
}

/// Draw the column between two side-by-side windows.
///
/// Without it the left pane's text and the right pane's touch wherever prose
/// fills both widths, and two documents read as one. A stacked split needs
/// nothing: each pane ends in its own status line.
pub fn paint_border(
    theme: &Theme,
    area: Rect,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    let style = theme.style(Role::Border);
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            let cell = &mut buf[(x, y)];
            cell.set_symbol("\u{2502}");
            cell.set_style(style);
        }
        mark_row(
            &mut roles,
            y as usize,
            area.x as usize,
            area.width as usize,
            Role::Border,
        );
    }
}

/// Where each tab sits on the bar: `(index, start column, width)`, clipped to
/// the bar and skipping any tab that does not fit at all.
///
/// The painter and the mouse read this, so a click lands on the tab the user
/// can see rather than on one computed a second way.
fn tab_spans(names: &[String], width: usize) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    let mut x = 0usize;
    for (index, name) in names.iter().enumerate() {
        if x >= width {
            break;
        }
        let label_len = format!(" {name} ").chars().count();
        let len = label_len.min(width - x);
        out.push((index, x, len));
        x += len;
        if x < width && index + 1 < names.len() {
            x += 1; // the separator
        }
    }
    out
}

/// The tab a column on the tab bar belongs to, if any. A click on a
/// separator belongs to no tab.
pub fn tab_at(names: &[String], width: usize, column: usize) -> Option<usize> {
    tab_spans(names, width)
        .into_iter()
        .find(|(_, start, len)| column >= *start && column < start + len)
        .map(|(index, _, _)| index)
}

/// Blank `rows` rows from the top of `area`, symbols as well as styles.
///
/// Every overlay is painted over a document pane that was already painted in
/// the same frame, so writing only the overlay's own characters leaves the
/// document showing through to the right of each short line - `Characters:
/// 522XXXXXXXX line 1` and the like. `set_style` alone does not help: it
/// recolours the stale symbol instead of removing it. `reset` clears both,
/// which is what [`paint_list_overlay`] has always done and what the rest of
/// the overlays did not.
fn clear_overlay_rows(buf: &mut Buffer, area: Rect, rows: u16) {
    let rows = rows.min(area.height);
    for y in area.y..area.y + rows {
        for x in area.x..area.x + area.width {
            buf[(x, y)].reset();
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
/// `start` and `end` are `(line, column)` pairs where the column is a screen
/// column and `end`'s is exclusive. Both translations are the caller's: it
/// has the line's text and the tab width, and a character offset is not a
/// column once a line holds a tab or a wide character. vim's characterwise
/// selection is inclusive of its last character, so the caller turns that
/// into the column past it.
///
/// Rows are scrolled and panned like the rest of the editor, so the
/// highlight lines up with the text it covers.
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
            last.1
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

/// The rendered document as ANSI-colored text, for copying out of emi and
/// pasting into another terminal.
///
/// Roles resolve through the same [`Theme`] the screen uses, so the clipboard
/// carries the colors the reader showed rather than a second opinion about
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

/// The SGR color parameter for a ratatui color.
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
    // The prompt sits on a row the document pane already filled.
    clear_overlay_rows(buf, area, 1);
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
    // Whatever sigil the line wants is the caller's: `/` for a search, `:`
    // for a command, nothing at all for a status message or a confirmation.
    // Painting a `/` here put one in front of every one of them.
    buf.set_stringn(area.x, area.y, text, width, style);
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

/// One page of the help: a title for its tab and rows of a key, or the
/// few keys that do one thing, and what it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpPage {
    pub title: String,
    pub rows: Vec<(String, String)>,
}

impl HelpPage {
    /// The widest key on the page, which is the key column's width.
    pub fn key_width(&self) -> usize {
        self.rows
            .iter()
            .map(|(key, _)| UnicodeWidthStr::width(key.as_str()))
            .max()
            .unwrap_or(0)
    }

    /// The width of the widest row once its columns are laid out.
    fn row_width(&self) -> usize {
        let key_w = self.key_width();
        self.rows
            .iter()
            .map(|(_, does)| key_w + 2 + UnicodeWidthStr::width(does.as_str()))
            .max()
            .unwrap_or(0)
    }

    /// The page's rows as text lines, the key column padded so the two
    /// columns line up: what `--help` prints and what the window paints.
    pub fn lines(&self) -> Vec<String> {
        let key_w = self.key_width();
        self.rows
            .iter()
            .map(|(key, does)| format!("{key:<key_w$}  {does}"))
            .collect()
    }
}

/// The widest a help box gets, border included. Past this the key tables
/// are a ribbon across the screen rather than a window on it.
const HELP_MAX_WIDTH: u16 = 84;

/// The rows a help window spends on things other than a page's rows: the
/// border above and below, the tab strip and the rule under it.
pub const HELP_FRAME_ROWS: u16 = 4;

/// The hint in the window's bottom edge.
const HELP_HINT: &str = " Left/Right page \u{b7} Up/Down scroll \u{b7} Esc closes ";

/// The tab strip: every title with a space each side, so the active one can
/// be painted as a block.
fn help_tabs(pages: &[HelpPage]) -> Vec<String> {
    pages
        .iter()
        .map(|page| format!(" {} ", page.title))
        .collect()
}

/// Where the help window goes: a box centered in `screen`, as wide as the
/// widest row of any page (or the tab strip, or the hint) plus a column of
/// padding each side and the border, cut to the screen less a two-column
/// margin and to `HELP_MAX_WIDTH`; as tall as the longest page plus the
/// frame rows, cut to the screen less a row above and below. The same box
/// for every page, so switching pages moves nothing. Computed before the
/// frame is drawn, as every overlay's geometry is, so the app can know how
/// many rows the box shows.
pub fn help_box(screen: Rect, pages: &[HelpPage]) -> Rect {
    let tabs: usize = help_tabs(pages)
        .iter()
        .map(|t| t.chars().count())
        .sum::<usize>()
        + 1;
    let widest = pages
        .iter()
        .map(HelpPage::row_width)
        .max()
        .unwrap_or(0)
        .max(tabs)
        .max(HELP_HINT.chars().count()) as u16;
    let longest = pages.iter().map(|page| page.rows.len()).max().unwrap_or(0) as u16;
    let width = (widest + 4)
        .min(HELP_MAX_WIDTH)
        .min(screen.width.saturating_sub(4))
        .max(screen.width.min(4));
    let height = (longest + HELP_FRAME_ROWS)
        .min(screen.height.saturating_sub(2))
        .max(screen.height.min(HELP_FRAME_ROWS + 1));
    let x = screen.x + (screen.width.saturating_sub(width)) / 2;
    let y = screen.y + (screen.height.saturating_sub(height)) / 2;
    Rect::new(x, y, width, height)
}

/// Paint the help window into `area`, the box `help_box` gave: a border
/// with `Help` set into its top edge and the hint in its bottom edge, the
/// tab strip with page `page` lit, a rule, and that page's rows from
/// `scroll` inside a column of padding.
#[allow(clippy::too_many_arguments)]
pub fn paint_help(
    theme: &Theme,
    area: Rect,
    pages: &[HelpPage],
    page: usize,
    scroll: usize,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width < 4 || area.height < HELP_FRAME_ROWS + 1 {
        return;
    }
    clear_overlay_rows(buf, area, area.height);
    let border = theme.style(Role::OutlineItem);
    let lit = theme.style(Role::StatusLine);
    let plain = theme.style(Role::Plain);
    let right = area.x + area.width - 1;
    let bottom = area.y + area.height - 1;
    let rule_y = area.y + 2;
    for y in area.y..=bottom {
        let (left_glyph, right_glyph, fill) = if y == area.y {
            ("\u{250c}", "\u{2510}", "\u{2500}")
        } else if y == bottom {
            ("\u{2514}", "\u{2518}", "\u{2500}")
        } else if y == rule_y {
            ("\u{251c}", "\u{2524}", "\u{2500}")
        } else {
            ("\u{2502}", "\u{2502}", " ")
        };
        buf.set_stringn(area.x, y, left_glyph, 1, border);
        for x in area.x + 1..right {
            buf.set_stringn(x, y, fill, 1, border);
        }
        buf.set_stringn(right, y, right_glyph, 1, border);
        mark_row(
            &mut roles,
            y as usize,
            area.x as usize,
            area.width as usize,
            Role::OutlineItem,
        );
    }
    // The title in the top edge and the hint in the bottom one, each
    // centered between the corners.
    let inner = area.width as usize - 2;
    let title = " Help ";
    let title_x = area.x + 1 + (inner.saturating_sub(title.len()) / 2) as u16;
    buf.set_stringn(title_x, area.y, title, inner, lit);
    mark_row(
        &mut roles,
        area.y as usize,
        title_x as usize,
        title.len().min(inner),
        Role::StatusLine,
    );
    let hint_len = HELP_HINT.chars().count().min(inner);
    let hint_x = area.x + 1 + ((inner - hint_len) / 2) as u16;
    buf.set_stringn(hint_x, bottom, HELP_HINT, inner, border);
    // The tab strip, one column in: the page on show is lit.
    let text_x = area.x + 2;
    let text_w = area.width as usize - 4;
    let mut x = text_x;
    for (index, tab) in help_tabs(pages).iter().enumerate() {
        let len = tab.chars().count();
        if (x - text_x) as usize + len > text_w {
            break;
        }
        let (style, role) = if index == page {
            (lit, Role::StatusLine)
        } else {
            (plain, Role::Plain)
        };
        buf.set_stringn(x, area.y + 1, tab, len, style);
        mark_row(&mut roles, area.y as usize + 1, x as usize, len, role);
        x += len as u16 + 1;
    }
    // The page's rows, key column and action column already lined up.
    let rows = area.height as usize - HELP_FRAME_ROWS as usize;
    let Some(page) = pages.get(page) else {
        return;
    };
    for (i, line) in page.lines().iter().skip(scroll).take(rows).enumerate() {
        let y = rule_y + 1 + i as u16;
        buf.set_stringn(text_x, y, line, text_w, plain);
        mark_row(&mut roles, y as usize, text_x as usize, text_w, Role::Plain);
    }
}

/// Paint the diagnostics overlay: one line per problem, selection active.
pub fn paint_diagnostics(
    theme: &Theme,
    area: Rect,
    diagnostics: &[Diagnostic],
    selection: usize,
    note: Option<&str>,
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
    // The title, the gap row under it and the item rows, but no further: the
    // document below the list is meant to show through.
    let drawn = lines.len().saturating_sub(start).min(avail);
    let occupied = if drawn == 0 { 1 } else { 2 + drawn };
    clear_overlay_rows(buf, area, occupied as u16);
    // The note says what the spellchecker is doing, or why it is not: a
    // list with no spelling problems in it reads the same whether the words
    // are right or nothing looked at them.
    let title = match note {
        Some(note) => format!("Problems ({}) \u{b7} {note}", diagnostics.len()),
        None => format!("Problems ({})", diagnostics.len()),
    };
    buf.set_stringn(area.x, area.y, title, area.width as usize, title_style);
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
    // Only the rows the overlay actually writes: it is a panel anchored at
    // the top of the pane, and the document below it is meant to show.
    clear_overlay_rows(buf, area, lines.len() as u16);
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
    use super::{Pattern, Theme, paint, tab_at};
    use crate::core::layout::Layout;
    use crate::core::md::render;
    use crate::core::model::Role;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::{Color, Modifier};

    /// Paint a document and read the cells back, one string per cell so a
    /// continuation cell is visible as the empty string it has to be.
    fn cells(md: &str, w: u16, h: u16, x_scroll: usize) -> Vec<Vec<String>> {
        let doc = render(md);
        let layout = Layout::build(&doc, w as usize, true, false, 4);
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        paint(
            &layout,
            &Theme::default(),
            area,
            0,
            x_scroll,
            None,
            &mut buf,
            None,
        );
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect())
            .collect()
    }

    /// The role each column was painted with, which is what the golden
    /// screens record and what a search hit has to line up with.
    fn roles_of(md: &str, w: u16, h: u16, query: &str) -> Vec<Vec<Role>> {
        let doc = render(md);
        let layout = Layout::build(&doc, w as usize, true, false, 4);
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let mut roles = vec![vec![Role::Plain; w as usize]; h as usize];
        paint(
            &layout,
            &Theme::default(),
            area,
            0,
            0,
            Pattern::new(query).as_ref(),
            &mut buf,
            Some(&mut roles),
        );
        roles
    }

    #[test]
    fn a_click_on_the_tab_bar_lands_on_the_tab_under_it() {
        let names = vec!["a.md".to_string(), "bb.md".to_string()];
        // ` a.md ` is columns 0 to 5, the separator is 6, ` bb.md ` is 7 to 13.
        assert_eq!(tab_at(&names, 40, 0), Some(0));
        assert_eq!(tab_at(&names, 40, 5), Some(0));
        assert_eq!(tab_at(&names, 40, 6), None, "the separator is nobody's tab");
        assert_eq!(tab_at(&names, 40, 7), Some(1));
        assert_eq!(tab_at(&names, 40, 13), Some(1));
        assert_eq!(tab_at(&names, 40, 14), None, "past the last tab");
    }

    #[test]
    fn a_click_past_a_clipped_tab_bar_hits_nothing() {
        // A bar too narrow for its tabs clips the last one it draws and
        // draws no more. A click has to agree with what is there.
        let names = vec!["one.md".to_string(), "two.md".to_string()];
        assert_eq!(tab_at(&names, 8, 7), Some(0), "the first tab, clipped");
        assert_eq!(tab_at(&names, 8, 9), None, "past the bar itself");
        assert_eq!(tab_at(&[], 40, 0), None);
    }

    #[test]
    fn painting_into_an_area_with_no_columns_or_rows_does_nothing() {
        // The event loop refuses to draw at this size, because a pty starts
        // at 0x0 and ratatui panics on the first write outside its buffer.
        // This is the second line of that defense: the painter itself must
        // not be the thing that reaches for a cell that is not there.
        let doc = render("# Title\n\nSome text.\n");
        let layout = Layout::build(&doc, 10, true, false, 4);
        for (w, h) in [(0u16, 0u16), (0, 4), (4, 0)] {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            paint(&layout, &Theme::default(), area, 0, 0, None, &mut buf, None);
        }
    }

    #[test]
    fn a_family_emoji_is_one_cell_two_columns_wide() {
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let doc = render(&format!("a {family} b\n"));
        let layout = Layout::build(&doc, 10, true, false, 4);
        let area = Rect::new(0, 0, 10, 1);
        let mut buf = Buffer::empty(area);
        paint(&layout, &Theme::default(), area, 0, 0, None, &mut buf, None);
        assert_eq!(buf[(0, 0)].symbol(), "a");
        assert_eq!(
            buf[(2, 0)].symbol(),
            family,
            "the whole cluster in one cell"
        );
        assert_eq!(buf[(3, 0)].symbol(), "", "the second column is the glyph's");
        assert_eq!(buf[(4, 0)].symbol(), " ");
        assert_eq!(buf[(5, 0)].symbol(), "b");
        // A search hit on the character after the family lands on its cell.
        let roles = roles_of(&format!("a {family} b\n"), 10, 1, "b");
        assert_eq!(roles[0][5], Role::Match);
        assert_eq!(roles[0][2], Role::Plain);
    }

    #[test]
    fn a_search_hit_on_wide_text_covers_the_columns_it_occupies() {
        // A hit is measured in characters and painted in columns, and a wide
        // character is one of the first and two of the second. Counting with
        // either number alone puts the highlight in the wrong place.
        let roles = roles_of("あ日本語あ\n", 16, 2, "日本");
        assert_eq!(
            roles[0][..10],
            [
                Role::Plain,
                Role::Plain,
                Role::Match,
                Role::Match,
                Role::Match,
                Role::Match,
                Role::Plain,
                Role::Plain,
                Role::Plain,
                Role::Plain
            ],
            "two characters, four columns, starting after one wide character"
        );
    }

    #[test]
    fn a_wide_glyph_leaves_the_column_it_covers_empty() {
        // ratatui's diff skips the cell after a wide symbol, and the terminal
        // has already advanced two columns for the glyph. Packing two wide
        // characters into two adjacent cells is what made a CJK line show
        // its first character and stop.
        let rows = cells("日本語\n", 12, 2, 0);
        assert_eq!(rows[0][0], "日");
        assert_eq!(rows[0][1], "", "the column the glyph covers");
        assert_eq!(rows[0][2], "本");
        assert_eq!(rows[0][3], "");
        assert_eq!(rows[0][4], "語");
        assert_eq!(rows[0][5], "");
        // And nothing past the text.
        assert_eq!(rows[0][6], " ");
    }

    #[test]
    fn a_combining_mark_joins_the_cell_before_it() {
        // `e` then U+0301 is one character on screen and has to be one cell:
        // given a cell of its own the mark combines with whatever the
        // terminal drew there last.
        let rows = cells("Cafe\u{301}!\n", 12, 2, 0);
        assert_eq!(rows[0][0], "C");
        assert_eq!(rows[0][3], "e\u{301}");
        assert_eq!(rows[0][4], "!", "the next character keeps its own cell");
    }

    #[test]
    fn a_lone_combining_mark_has_no_cell_to_join() {
        // Nothing a terminal could draw, and a cell of its own would attach
        // it to the character before it on screen, which is not in this row.
        let rows = cells("\u{301}x\n", 8, 2, 0);
        assert_eq!(rows[0][0], "x");
    }

    #[test]
    fn a_wide_glyph_does_not_hang_over_the_right_edge() {
        // Half a glyph is not a character, and the cell it would spill into
        // belongs to the pane next door.
        let rows = cells("a日本\n", 4, 2, 0);
        assert_eq!(rows[0][0], "a");
        assert_eq!(rows[0][1], "日");
        assert_eq!(rows[0][2], "");
        // Column 3 is the last one and the next glyph needs two.
        assert_eq!(rows[0][3], " ");
    }

    #[test]
    fn panning_onto_the_middle_of_a_wide_glyph_blanks_it() {
        // A code row panned by one column starts inside the first glyph. A
        // terminal cannot draw half of one, so the column it leaves visible
        // is blank rather than filled with a character that is not there.
        let rows = cells("```\n日本語\n```\n", 8, 3, 1);
        assert_eq!(rows[0][0], " ", "the right half of 日");
        assert_eq!(rows[0][1], "本");
        assert_eq!(rows[0][2], "");
        assert_eq!(rows[0][3], "語");
    }

    #[test]
    fn a_tab_in_a_code_block_is_drawn_as_its_width_in_spaces() {
        // The layout expands it, so by the time a row is painted a
        // tab-indented line is indented by `tab_width` columns of ordinary
        // spaces - and the terminal never sees a tab character at all.
        let rows = cells("```\n\tx\n```\n", 8, 3, 0);
        assert_eq!(rows[0][..5].join(""), "    x");
    }

    #[test]
    fn matching_roles_resolve_to_styles() {
        // The built-in dark theme: a match is drawn as dark text on a pale
        // yellow, which is the same contrast the old hard-coded
        // black-on-yellow gave, from the palette rather than a named color.
        let theme = Theme::default();
        assert_eq!(
            theme.style(Role::Match),
            ratatui::style::Style::default()
                .fg(Color::Rgb(0x11, 0x11, 0x1b))
                .bg(Color::Rgb(0xf9, 0xe2, 0xaf))
        );
        assert_eq!(
            theme.style(Role::Strikethrough).fg,
            Some(Color::Rgb(0x6c, 0x70, 0x86))
        );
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

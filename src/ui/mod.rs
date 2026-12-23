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

use crate::core::edit::Cursor;
use crate::core::layout::Layout;
use crate::core::line::Line;
use crate::core::live::Live;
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
    // A screen of one row has none for the tabs.
    let area = area.intersection(buf.area);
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

/// What is inside a box: its rectangle less the line drawn around it.
pub fn inner(area: Rect) -> Rect {
    Rect::new(
        area.x.saturating_add(1),
        area.y.saturating_add(1),
        area.width.saturating_sub(2),
        area.height.saturating_sub(2),
    )
}

/// A window's content: its rectangle less the title strip along its top and
/// the margin around its text, which gives way in a window with no room for
/// it. The one function that knows either; the painter, the mouse and the
/// scroll heights all ask it.
pub fn pane_inner(area: Rect) -> Rect {
    let margin = pane_margin(area.width);
    let top = (1 + u16::from(area.height >= 8)).min(area.height);
    Rect::new(
        area.x + margin,
        area.y + top,
        area.width - 2 * margin,
        area.height - top,
    )
}

fn pane_margin(width: u16) -> u16 {
    match width {
        0..=7 => 0,
        8..=15 => 1,
        _ => 2,
    }
}

/// Paint a window's title strip along the top of `area`, and return the
/// window's content rectangle. The strip of the window that has the keys is
/// lit, with a mark at its start.
pub fn paint_pane(
    theme: &Theme,
    area: Rect,
    title: &str,
    focused: bool,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) -> Rect {
    if area.width == 0 || area.height == 0 {
        return pane_inner(area);
    }
    let role = if focused {
        Role::StatusLine
    } else {
        Role::PaneTitle
    };
    let style = theme.style(role);
    let width = area.width as usize;
    buf.set_stringn(area.x, area.y, " ".repeat(width), width, style);
    mark_row(&mut roles, area.y as usize, area.x as usize, width, role);
    if focused {
        let mark = theme.style(Role::BorderFocus);
        let mark = Style {
            fg: mark.fg.or(style.fg),
            ..style
        };
        buf.set_stringn(area.x, area.y, "\u{258c}", 1, mark);
        mark_row(
            &mut roles,
            area.y as usize,
            area.x as usize,
            1,
            Role::BorderFocus,
        );
    }
    let indent = pane_margin(area.width).max(1);
    let room = area.width.saturating_sub(2 * indent) as usize;
    buf.set_stringn(
        area.x + indent.min(area.width - 1),
        area.y,
        title,
        room,
        style,
    );
    pane_inner(area)
}

/// Draw the column between two side-by-side windows.
pub fn paint_divider(
    theme: &Theme,
    area: Rect,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    let style = theme.style(Role::Border);
    for y in area.top()..area.bottom() {
        buf.set_stringn(area.x, y, "\u{2502}", 1, style);
        mark_row(&mut roles, y as usize, area.x as usize, 1, Role::Border);
    }
}

/// The bar along the bottom of the screen: what the focused window is doing,
/// its file, and where it is. A message takes the file's place, and the
/// whole bar if it needs it; a file name gives way to where it is, since its
/// window says it too.
#[derive(Debug, Clone, Copy)]
pub struct StatusBar<'a> {
    /// `READ`, `EDIT` or `SELECT`, or the panel that has the keys.
    pub mode: &'a str,
    /// The colour of that word.
    pub role: Role,
    pub name: &'a str,
    pub message: Option<&'a str>,
    pub detail: &'a str,
}

pub fn paint_status_bar(
    theme: &Theme,
    area: Rect,
    bar: &StatusBar,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = area.width as usize;
    let mut set = |x: usize, text: &str, role: Role| {
        let room = width.saturating_sub(x);
        if room > 0 {
            let x = area.x + x as u16;
            buf.set_stringn(x, area.y, text, room, theme.style(role));
            let len = UnicodeWidthStr::width(text).min(room);
            mark_row(&mut roles, area.y as usize, x as usize, len, role);
        }
    };
    set(0, &" ".repeat(width), Role::StatusBar);
    let mode = format!(" {} ", bar.mode);
    set(0, &mode, bar.role);
    let from = mode.chars().count() + 1;
    // A column at the right edge, and two between the text and the detail.
    let detail_at = width.checked_sub(UnicodeWidthStr::width(bar.detail) + 1);
    let room = detail_at.map_or(0, |at| at.saturating_sub(from + 2));
    let text = bar.message.unwrap_or(bar.name);
    let fits = UnicodeWidthStr::width(text) <= room;
    if fits || bar.message.is_some() {
        set(from, text, Role::StatusBar);
    }
    if let Some(at) = detail_at
        && at > from
        && (fits || bar.message.is_none())
    {
        set(at, bar.detail, Role::PaneTitle);
        // An underline is a title's, where the theme has one, and not a bar's.
        let end = Rect::new(area.x + at as u16, area.y, (width - at) as u16, 1);
        buf.set_style(end, Style::new().remove_modifier(Modifier::UNDERLINED));
    }
}

/// Draw a single-line box around `area` with `title` set into its top edge
/// and `hint` into its bottom edge, both at the left and cut to the edge,
/// and return the content rectangle inside it. What an overlay is drawn in.
pub fn paint_box(
    theme: &Theme,
    area: Rect,
    title: &str,
    hint: &str,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) -> Rect {
    if area.width == 0 || area.height == 0 {
        return inner(area);
    }
    let border = theme.style(Role::BorderFocus);
    let width = area.width as usize;
    let bottom = area.y + area.height - 1;
    // A one-row box is a bottom edge.
    for y in area.y..=bottom {
        let (left, right, fill) = if y == bottom {
            ("\u{2514}", "\u{2518}", "\u{2500}")
        } else if y == area.y {
            ("\u{250c}", "\u{2510}", "\u{2500}")
        } else {
            ("\u{2502}", "\u{2502}", " ")
        };
        let row = format!("{left}{}{right}", fill.repeat(width.saturating_sub(2)));
        buf.set_stringn(area.x, y, row, width, border);
        mark_row(
            &mut roles,
            y as usize,
            area.x as usize,
            width,
            Role::BorderFocus,
        );
    }
    // A stroke of the line, then the text; the corner stays whatever it is.
    let edge = width.saturating_sub(3);
    let mut set_into_edge = |text: &str, y: u16, role: Role| {
        if edge == 0 || text.is_empty() {
            return;
        }
        let shown: String = format!(" {text} ").chars().take(edge).collect();
        buf.set_stringn(area.x + 2, y, &shown, edge, theme.style(role));
        let len = shown.chars().count();
        mark_row(&mut roles, y as usize, area.x as usize + 2, len, role);
    };
    if area.height > 1 {
        set_into_edge(title, area.y, Role::StatusLine);
    }
    set_into_edge(hint, bottom, Role::BorderFocus);
    inner(area)
}

/// A window's title: the file name, with `[+]` in front while the buffer
/// holds unsaved edits.
pub fn pane_title(path: &Path, modified: bool) -> String {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("(unnamed)");
    if modified {
        format!("[+] {name}")
    } else {
        name.to_string()
    }
}

/// Where the reader is: the wrap state, the source line at the top of the
/// window, and how far down the page that is. `height` is the content rows.
pub fn status_text(
    layout: &Layout,
    scroll: usize,
    x_scroll: usize,
    wrap: bool,
    height: usize,
) -> String {
    let top_line = layout.rows.get(scroll).map_or(0, |row| row.source_line);
    let total_lines = layout
        .rows
        .iter()
        .map(|row| row.source_line)
        .max()
        .unwrap_or(0);
    let max_scroll = layout.rows.len().saturating_sub(height);
    let place = match scroll {
        _ if max_scroll == 0 => "All".to_string(),
        0 => "Top".to_string(),
        _ if scroll >= max_scroll => "End".to_string(),
        _ => format!("{}%", scroll * 100 / max_scroll),
    };
    let wrap_state = if wrap { "wrap" } else { "no wrap" };
    let pan = pan_text(x_scroll);
    format!("{wrap_state}{pan}    Ln {top_line} of {total_lines}    {place}")
}

/// Where the editor is: the cursor's line and column, and how many lines
/// there are.
pub fn edit_status_text(status: &EditStatus) -> String {
    let pan = pan_text(status.x_scroll);
    let lines = status.total_lines;
    let unit = if lines == 1 { "line" } else { "lines" };
    format!(
        "Ln {}, Col {}{pan}    {lines} {unit}",
        status.line, status.col
    )
}

/// How far a window is panned to the right, when it is.
fn pan_text(x_scroll: usize) -> String {
    if x_scroll == 0 {
        String::new()
    } else {
        format!("    pan {x_scroll}")
    }
}

// -- the menu bar -----------------------------------------------------------

/// One row of an open menu, as the painter takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuRow {
    Item {
        label: &'static str,
        keys: &'static str,
        /// For a switch, whether it is on. A menu with any switch in it
        /// indents every label by the tick's column.
        check: Option<bool>,
    },
    /// The line between two groups.
    Rule,
}

/// Where each menu name sits on the bar: `(index, start column, width)`,
/// each name with a space either side and a gap between names, clipped to
/// the bar.
pub fn menu_spans(titles: &[&str], width: usize) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    let mut x = 1usize;
    for (index, title) in titles.iter().enumerate() {
        if x >= width {
            break;
        }
        let len = (title.chars().count() + 2).min(width - x);
        out.push((index, x, len));
        x += len + 1;
    }
    out
}

/// The menu a column on the bar belongs to, if any.
pub fn menu_at(titles: &[&str], width: usize, column: usize) -> Option<usize> {
    menu_spans(titles, width)
        .into_iter()
        .find(|(_, start, len)| column >= *start && column < start + len)
        .map(|(index, _, _)| index)
}

/// Paint the menu bar: every title with its first letter underlined, which
/// is the `Alt` letter that opens it, and the open menu's title lit.
pub fn paint_menu_bar(
    theme: &Theme,
    area: Rect,
    titles: &[&str],
    open: Option<usize>,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = area.width as usize;
    let bar = theme.style(Role::Tab);
    for x in area.x..area.x + area.width {
        buf[(x, area.y)].set_symbol(" ").set_style(bar);
    }
    mark_row(
        &mut roles,
        area.y as usize,
        area.x as usize,
        width,
        Role::Tab,
    );
    for (index, start, len) in menu_spans(titles, width) {
        let (style, role) = if open == Some(index) {
            (theme.style(Role::TabActive), Role::TabActive)
        } else {
            (bar, Role::Tab)
        };
        let label = format!(" {} ", titles[index]);
        let x = area.x + start as u16;
        buf.set_stringn(x, area.y, &label, len, style);
        // The mnemonic: the first letter, underlined.
        if len > 1 {
            buf[(x + 1, area.y)].set_style(style.add_modifier(Modifier::UNDERLINED));
        }
        mark_row(&mut roles, area.y as usize, x as usize, len, role);
    }
}

/// Where an open menu drops: a box under its title on the bar, as wide as
/// its widest row plus the padding and the frame, as tall as its rows plus
/// the frame, kept on the screen.
pub fn menu_box(screen: Rect, bar_y: u16, titles: &[&str], index: usize, rows: &[MenuRow]) -> Rect {
    let start = menu_spans(titles, screen.width as usize)
        .into_iter()
        .find(|(i, _, _)| *i == index)
        .map_or(0, |(_, start, _)| start) as u16;
    let width = menu_width(rows).min(screen.width);
    let height = (rows.len() as u16 + 2).min(screen.height.saturating_sub(bar_y + 1));
    let x = (screen.x + start).min(screen.x + screen.width.saturating_sub(width));
    Rect::new(x, bar_y + 1, width, height)
}

/// Where a menu opened on something at `x`, `y` goes: below and to the right
/// of it, or as near to that as keeps it on the screen.
pub fn menu_box_at(screen: Rect, x: u16, y: u16, rows: &[MenuRow]) -> Rect {
    let width = menu_width(rows).min(screen.width);
    let height = (rows.len() as u16 + 2).min(screen.height);
    Rect::new(
        x.min(screen.right() - width),
        (y + 1).min(screen.bottom() - height),
        width,
        height,
    )
}

/// The width of the box a menu's rows need.
fn menu_width(rows: &[MenuRow]) -> u16 {
    let widest = rows
        .iter()
        .map(|row| match row {
            MenuRow::Item { label, keys, .. } => {
                UnicodeWidthStr::width(*label) + 3 + UnicodeWidthStr::width(*keys)
            }
            MenuRow::Rule => 0,
        })
        .max()
        .unwrap_or(0) as u16
        + if has_checks(rows) { 2 } else { 0 };
    widest + 4
}

/// Whether a menu has a switch in it, and so a column for ticks.
fn has_checks(rows: &[MenuRow]) -> bool {
    rows.iter()
        .any(|row| matches!(row, MenuRow::Item { check: Some(_), .. }))
}

/// The first row an open menu shows: the top one while the whole menu fits,
/// and otherwise as far down as keeps the selection in view. One arithmetic
/// for the painter and for a press on a row.
pub fn menu_start(rows: usize, selection: usize, height: usize) -> usize {
    selection
        .saturating_sub(height / 2)
        .min(rows.saturating_sub(height))
}

/// Paint an open menu into `area`, the box `menu_box` gave: each item is its
/// label with its key at the right edge, the selected one lit, and a rule
/// runs from edge to edge.
pub fn paint_menu(
    theme: &Theme,
    area: Rect,
    rows: &[MenuRow],
    selection: usize,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width < 4 || area.height < 3 {
        return;
    }
    clear_overlay_rows(buf, area, area.height);
    let inner = paint_box(theme, area, "", "", buf, roles.as_deref_mut());
    let width = inner.width as usize - 2;
    let height = inner.height as usize;
    let start = menu_start(rows.len(), selection, height);
    let checks = has_checks(rows);
    for (i, row) in rows.iter().enumerate().skip(start).take(height) {
        let y = inner.y + (i - start) as u16;
        let MenuRow::Item { label, keys, check } = row else {
            let line = format!("├{}┤", "─".repeat(inner.width as usize));
            let edge = Role::BorderFocus;
            buf.set_stringn(area.x, y, &line, area.width as usize, theme.style(edge));
            mark_row(
                &mut roles,
                y as usize,
                area.x as usize,
                area.width as usize,
                edge,
            );
            continue;
        };
        let role = if i == selection {
            Role::PickerActive
        } else {
            Role::Picker
        };
        let label_w = width.saturating_sub(UnicodeWidthStr::width(*keys) + 2);
        let tick = match check {
            Some(true) => "✓ ",
            _ if checks => "  ",
            _ => "",
        };
        let label: String = tick.chars().chain(label.chars()).take(label_w).collect();
        let line = format!(" {label:<label_w$}  {keys} ");
        buf.set_stringn(inner.x, y, &line, inner.width as usize, theme.style(role));
        mark_row(
            &mut roles,
            y as usize,
            inner.x as usize,
            inner.width as usize,
            role,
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
/// Paint a list in a box over a window area: the title in the top edge,
/// the rows inside, the selected row in `active_role`, and the list
/// scrolled so the selection stays in view. Shared by the
/// fuzzy picker, the links, the cross-file search and the replace list.
#[allow(clippy::too_many_arguments)]
pub fn paint_list_overlay(
    theme: &Theme,
    area: Rect,
    title: &str,
    rows: &[(String, Role)],
    selection: usize,
    active_role: Role,
    status: &str,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    // Clear the overlay so it reads as a window over the document.
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            buf[(x, y)].reset();
        }
    }
    let inner = paint_box(theme, area, title, status, buf, roles.as_deref_mut());
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let width = inner.width as usize;
    let list_height = inner.height as usize;
    let visible_start = list_start(selection, list_height);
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
        let y = inner.y + offset as u16;
        buf.set_stringn(inner.x, y, row, width, theme.style(used_role));
        mark_row(
            &mut roles,
            y as usize,
            inner.x as usize,
            row.chars().count().min(width),
            used_role,
        );
    }
}

/// The first row a list overlay shows: the selection is kept at the middle
/// of the viewport, so the list scrolls around it. One arithmetic for the
/// painter and for a click on a row, as `outline_start` is for the outline.
pub fn list_start(selection: usize, list_height: usize) -> usize {
    selection.saturating_sub(list_height / 2)
}

/// The fuzzy file picker overlay: the query is the box's title, matches
/// follow, and `status` - a transient message, or nothing - sits in the
/// bottom edge, as it does for every overlay since milestone 15.
#[allow(clippy::too_many_arguments)]
pub fn paint_picker(
    theme: &Theme,
    area: Rect,
    query: &str,
    hint: &str,
    rows: &[String],
    selection: usize,
    status: &str,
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
        &pairs,
        selection,
        Role::PickerActive,
        status,
        buf,
        roles,
    );
}

/// One row of the Files panel, as the painter takes it.
#[derive(Debug, Clone)]
pub struct FileRow<'a> {
    pub depth: usize,
    /// The mark before a folder that says whether it is open.
    pub mark: &'static str,
    pub name: FileName<'a>,
    pub role: Role,
    /// Whether the file is open with changes that are not saved.
    pub unsaved: bool,
}

#[derive(Debug, Clone)]
pub enum FileName<'a> {
    Is(&'a str),
    /// The name being typed, in place.
    Typed(&'a Line),
}

/// Paint the Files panel: the tree's rows from `scroll` on, the selected one
/// lit while the keys are the panel's and marked while they are not.
#[allow(clippy::too_many_arguments)]
pub fn paint_files(
    theme: &Theme,
    area: Rect,
    rows: &[FileRow],
    selection: Option<usize>,
    scroll: usize,
    focused: bool,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let inner = paint_pane(theme, area, "Files", focused, buf, roles.as_deref_mut());
    let width = inner.width as usize;
    let shown = rows.iter().enumerate().skip(scroll);
    for (y, (index, row)) in (inner.top()..inner.bottom()).zip(shown) {
        let lit = selection == Some(index);
        let typed = matches!(row.name, FileName::Typed(_));
        let role = match (lit && !typed, focused) {
            (true, true) => Role::BrowserActive,
            (true, false) => Role::OutlineCurrent,
            (false, _) => row.role,
        };
        let style = theme.style(role);
        let mut set = |x: usize, text: &str, role: Role| {
            let room = width.saturating_sub(x);
            if room > 0 {
                let len = UnicodeWidthStr::width(text).min(room);
                buf.set_stringn(inner.x + x as u16, y, text, room, theme.style(role));
                mark_row(&mut roles, y as usize, inner.x as usize + x, len, role);
            }
        };
        // Two columns a level, and two for the mark; the root has none.
        let mark_at = row.depth * 2;
        let name_at = mark_at + if index == 0 { 0 } else { 2 };
        if lit && !typed {
            set(0, &" ".repeat(width), role);
        }
        set(mark_at, row.mark, role);
        match row.name {
            FileName::Is(name) => {
                let tag = if row.unsaved { 4 } else { 0 };
                let room = width.saturating_sub(name_at + tag);
                // The end of the root's path is the part that says where it is.
                let name = if index == 0 {
                    cut_front(name, room)
                } else {
                    cut(name, room)
                };
                set(name_at, &name, role);
                if row.unsaved && room > 0 {
                    set(width - 3, "[+]", if lit { role } else { Role::Strong });
                }
            }
            FileName::Typed(line) => {
                let room = width.saturating_sub(name_at);
                let (text, cursor) = line.window(room);
                set(name_at, &" ".repeat(room), Role::StatusLine);
                set(name_at, &text, Role::StatusLine);
                if cursor < room {
                    let x = inner.x + (name_at + cursor) as u16;
                    buf[(x, y)].set_style(theme.style(Role::Cursor));
                    mark_row(&mut roles, y as usize, x as usize, 1, Role::Cursor);
                }
            }
        }
        // The bar runs a column into the margin at each end.
        if lit && !typed && inner.x > area.x {
            for x in [inner.x - 1, inner.right()] {
                if x < area.right() {
                    buf.set_stringn(x, y, " ", 1, style);
                    mark_row(&mut roles, y as usize, x as usize, 1, role);
                }
            }
        }
    }
}

/// The end of `text` in `width` columns, after a `…` when some of it is not
/// shown.
fn cut_front(text: &str, width: usize) -> String {
    if UnicodeWidthStr::width(text) <= width || width == 0 {
        return cut(text, width);
    }
    let mut from = text.len();
    for (at, _) in text.grapheme_indices(true).rev() {
        if UnicodeWidthStr::width(&text[at..]) + 1 > width {
            break;
        }
        from = at;
    }
    format!("\u{2026}{}", &text[from..])
}

/// `text` in `width` columns, with a `…` when some of it is not shown.
fn cut(text: &str, width: usize) -> String {
    if UnicodeWidthStr::width(text) <= width {
        return text.to_string();
    }
    let mut out = String::new();
    for cluster in text.graphemes(true) {
        if UnicodeWidthStr::width(out.as_str()) + UnicodeWidthStr::width(cluster) + 1 > width {
            break;
        }
        out.push_str(cluster);
    }
    if width > 0 {
        out.push('\u{2026}');
    }
    out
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
    /// The active horizontal pan, when the cursor is off the left edge.
    pub x_scroll: usize,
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

/// Paint the editor's cursor, and the selection under it, over the rows of
/// `live` already in `area`. `scroll` is the first row shown and the pan.
#[allow(clippy::too_many_arguments)]
pub fn paint_editing(
    theme: &Theme,
    area: Rect,
    live: &Live,
    (scroll, x_scroll): (usize, usize),
    cursor: Cursor,
    selection: Option<(Cursor, Cursor)>,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if let Some((from, to)) = selection {
        for y in 0..area.height as usize {
            let Some((left, right)) = live.selected(scroll + y, from, to) else {
                continue;
            };
            paint_selection(
                theme,
                area,
                (y, left),
                (y, right),
                0,
                x_scroll,
                buf,
                roles.as_deref_mut(),
            );
        }
    }
    let (row, col) = live.cell_of(cursor);
    if let (Some(row), Some(col)) = (row.checked_sub(scroll), col.checked_sub(x_scroll)) {
        paint_cursor(theme, area, row, col, buf, roles);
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
/// The first heading the outline panel shows, so that the selection is on
/// screen: the list scrolls only as far as it must. Shared with the mouse,
/// which has to know which heading a row is.
pub fn outline_start(len: usize, selection: usize, avail: usize) -> usize {
    if len == 0 || avail == 0 {
        return 0;
    }
    selection
        .min(len - 1)
        .saturating_sub(avail - 1)
        .min(len.saturating_sub(avail))
}

/// Paint the outline panel: a window titled `title` holding the headings,
/// indented by level, the list scrolled only as far as keeps the selection
/// in view. `focused` says whether the keys are the panel's, which its title
/// strip and the selected heading both show.
#[allow(clippy::too_many_arguments)]
pub fn paint_outline(
    theme: &Theme,
    area: Rect,
    headings: &[HeadingEntry],
    selection: usize,
    title: &str,
    focused: bool,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let inner = paint_pane(theme, area, title, focused, buf, roles.as_deref_mut());
    if headings.is_empty() || inner.width == 0 || inner.height == 0 {
        return;
    }
    let width = inner.width as usize;
    let avail = inner.height as usize;
    let selection = selection.min(headings.len() - 1);
    let start = outline_start(headings.len(), selection, avail);
    for (i, heading) in headings.iter().enumerate().skip(start).take(avail) {
        let row_y = i - start;
        let indent = (heading.level as usize).saturating_sub(1) * 2;
        let indent_str = " ".repeat(indent.min(width));
        let max_text = width.saturating_sub(indent);
        let mut text = String::new();
        for ch in heading.text.chars().take(max_text) {
            text.push(ch);
        }
        let role = match (i == selection, focused) {
            (true, true) => Role::OutlineActive,
            (true, false) => Role::OutlineCurrent,
            (false, _) => Role::OutlineItem,
        };
        let y = inner.y + row_y as u16;
        let style = theme.style(role);
        // The selection is a bar, a column into the margin at each end.
        let air = u16::from(i == selection && inner.x > area.x);
        let bar = width + 2 * air as usize;
        buf.set_stringn(inner.x - air, y, " ".repeat(bar), bar, style);
        buf.set_stringn(inner.x, y, format!("{indent_str}{text}"), width, style);
        mark_row(&mut roles, y as usize, (inner.x - air) as usize, bar, role);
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

/// Where the Save As box goes: three rows in the middle of the screen, wide
/// enough for a real path where there is room.
pub fn save_as_box(screen: Rect) -> Rect {
    let width = screen
        .width
        .saturating_sub(4)
        .min(76)
        .max(screen.width.min(4));
    let height = screen.height.min(3);
    Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    )
}

/// Paint the Save As box: the path being typed with the cursor in it, or the
/// question when `replacing` names a file that is already there. `status` is
/// the reason a name was refused, in the bottom edge as for every overlay.
pub fn paint_save_as(
    theme: &Theme,
    area: Rect,
    line: &Line,
    replacing: Option<&Path>,
    status: &str,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    clear_overlay_rows(buf, area, area.height);
    let hint = match (status.is_empty(), replacing) {
        (false, _) => status,
        (true, None) => "Enter saves, Esc cancels",
        (true, Some(_)) => "y replaces it, n goes back",
    };
    let inner = paint_box(theme, area, "Save as", hint, buf, roles.as_deref_mut());
    if inner.width < 3 || inner.height == 0 {
        return;
    }
    // A column of air at each side, as in a menu.
    let row = Rect::new(inner.x + 1, inner.y, inner.width - 2, 1);
    let style = theme.style(Role::Picker);
    if let Some(path) = replacing {
        // The question is what must be read, so a long name gives way to it.
        const ASK: &str = " is already there. Replace it? (y/n)";
        let room = (row.width as usize).saturating_sub(ASK.chars().count());
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let name: String = name.chars().take(room).collect();
        buf.set_stringn(
            row.x,
            row.y,
            format!("{name}{ASK}"),
            row.width as usize,
            style,
        );
        return;
    }
    let (shown, column) = line.window(row.width as usize);
    buf.set_stringn(row.x, row.y, &shown, row.width as usize, style);
    paint_cursor(theme, row, 0, column, buf, roles);
}

/// Paint the reading-stats overlay over the content area.
pub fn paint_stats(
    theme: &Theme,
    area: Rect,
    stats: &ReadingStats,
    name: &str,
    status: &str,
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
    paint_overlay_lines(theme, area, &lines, status, buf, roles);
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
    /// columns line up and nothing wrapped: what `--help` prints.
    pub fn lines(&self) -> Vec<String> {
        self.wrapped(usize::MAX)
    }

    /// The page laid out for a text `width`: the key column padded as in
    /// `lines`, the action column wrapped at what is left of the width
    /// and its continuation rows indented under it, so the two columns
    /// stay two columns on a narrow screen. A width with fewer than
    /// `HELP_MIN_WRAP` columns for the action is not wrapped at all - there
    /// is nothing to wrap into - and the painter cuts it as it did before
    /// milestone 15.
    pub fn wrapped(&self, width: usize) -> Vec<String> {
        let key_w = self.key_width();
        let indent = key_w + 2;
        let avail = width.saturating_sub(indent);
        let mut out = Vec::new();
        for (key, does) in &self.rows {
            if avail < HELP_MIN_WRAP || UnicodeWidthStr::width(does.as_str()) <= avail {
                out.push(format!("{key:<key_w$}  {does}"));
                continue;
            }
            for (i, piece) in wrap_words(does, avail).into_iter().enumerate() {
                if i == 0 {
                    out.push(format!("{key:<key_w$}  {piece}"));
                } else {
                    out.push(format!("{:indent$}{piece}", ""));
                }
            }
        }
        out
    }
}

/// The fewest columns of action text worth wrapping into.
const HELP_MIN_WRAP: usize = 10;

/// Greedy word wrap by display width. A word wider than the width stands
/// on a line of its own and is cut by whoever paints it.
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut line_w = 0usize;
    for word in text.split_whitespace() {
        let w = UnicodeWidthStr::width(word);
        if line.is_empty() {
            line.push_str(word);
            line_w = w;
        } else if line_w + 1 + w <= width {
            line.push(' ');
            line.push_str(word);
            line_w += 1 + w;
        } else {
            lines.push(std::mem::take(&mut line));
            line.push_str(word);
            line_w = w;
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

/// The widest a help box gets, border included. Past this the key tables
/// are a ribbon across the screen rather than a window on it.
const HELP_MAX_WIDTH: u16 = 84;

/// The rows a help window spends on things other than a page's rows: the
/// border above and below, the tab strip and the rule under it.
pub const HELP_FRAME_ROWS: u16 = 4;

/// The hint in the window's bottom edge.
const HELP_HINT: &str = "Left/Right page \u{b7} Up/Down scroll \u{b7} Esc closes";

/// The tab strip: every title with a space each side, so the active one can
/// be painted as a block.
fn help_tabs(pages: &[HelpPage]) -> Vec<String> {
    pages
        .iter()
        .map(|page| format!(" {} ", page.title))
        .collect()
}

/// The help tab under `column` on the strip row of the box `area`, laid out
/// as `paint_help` lays it out: one column of padding inside the border,
/// each tab its title with a space either side, a space between tabs.
pub fn help_tab_at(pages: &[HelpPage], area: Rect, column: u16) -> Option<usize> {
    let text_x = area.x + 2;
    let text_w = help_text_width(area);
    let mut x = text_x;
    for (index, tab) in help_tabs(pages).iter().enumerate() {
        let len = tab.chars().count();
        if (x - text_x) as usize + len > text_w {
            break;
        }
        if column >= x && ((column - x) as usize) < len {
            return Some(index);
        }
        x += len as u16 + 1;
    }
    None
}

/// The columns of text a help box `area` shows: inside the border, one
/// column of padding each side.
pub fn help_text_width(area: Rect) -> usize {
    area.width.saturating_sub(4) as usize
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
        .max(HELP_HINT.chars().count() + 2) as u16;
    let width = (widest + 4)
        .min(HELP_MAX_WIDTH)
        .min(screen.width.saturating_sub(4))
        .max(screen.width.min(4));
    // As tall as the longest page once its rows are wrapped at the width
    // just chosen, so a narrow window grows down before it cuts.
    let text_w = width.saturating_sub(4) as usize;
    let longest = pages
        .iter()
        .map(|page| page.wrapped(text_w).len())
        .max()
        .unwrap_or(0) as u16;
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
    status: &str,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width < 4 || area.height < HELP_FRAME_ROWS + 1 {
        return;
    }
    clear_overlay_rows(buf, area, area.height);
    let border = theme.style(Role::BorderFocus);
    let lit = theme.style(Role::StatusLine);
    let plain = theme.style(Role::Plain);
    let right = area.x + area.width - 1;
    paint_box(
        theme,
        area,
        "Help",
        if status.is_empty() {
            HELP_HINT.trim()
        } else {
            status
        },
        buf,
        roles.as_deref_mut(),
    );
    // The rule under the tab strip, joined to the box.
    let rule_y = area.y + 2;
    buf.set_stringn(area.x, rule_y, "\u{251c}", 1, border);
    for x in area.x + 1..right {
        buf.set_stringn(x, rule_y, "\u{2500}", 1, border);
    }
    buf.set_stringn(right, rule_y, "\u{2524}", 1, border);
    mark_row(
        &mut roles,
        rule_y as usize,
        area.x as usize,
        area.width as usize,
        Role::BorderFocus,
    );
    // The tab strip, one column in: the page on show is lit.
    let text_x = area.x + 2;
    let text_w = help_text_width(area);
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
    for (i, line) in page
        .wrapped(text_w)
        .iter()
        .skip(scroll)
        .take(rows)
        .enumerate()
    {
        let y = rule_y + 1 + i as u16;
        buf.set_stringn(text_x, y, line, text_w, plain);
        mark_row(&mut roles, y as usize, text_x as usize, text_w, Role::Plain);
    }
}

/// Stack simple text lines in a box over `area`: the first line is its
/// title, the rest go inside.
fn paint_overlay_lines(
    theme: &Theme,
    area: Rect,
    lines: &[String],
    status: &str,
    buf: &mut Buffer,
    mut roles: Option<&mut Vec<Vec<Role>>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            buf[(x, y)].reset();
        }
    }
    let title = lines.first().map(String::as_str).unwrap_or("");
    let inner = paint_box(theme, area, title, status, buf, roles.as_deref_mut());
    let width = inner.width as usize;
    let style = theme.style(Role::Plain);
    for (i, line) in lines.iter().skip(1).take(inner.height as usize).enumerate() {
        let y = inner.y + i as u16;
        buf.set_stringn(inner.x, y, line, width, style);
        mark_row(&mut roles, y as usize, inner.x as usize, width, Role::Plain);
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

    #[test]
    fn a_help_page_wraps_its_action_column_under_itself() {
        use super::HelpPage;
        let page = HelpPage {
            title: "T".into(),
            rows: vec![
                ("Ctrl-Q".into(), "quit".into()),
                (
                    "F10".into(),
                    "open the menu bar, where every item shows its key".into(),
                ),
            ],
        };
        // Wide enough: one row each, the key column padded to the widest key.
        assert_eq!(
            page.lines(),
            vec![
                "Ctrl-Q  quit".to_string(),
                "F10     open the menu bar, where every item shows its key".to_string(),
            ]
        );
        // At thirty columns the action has twenty-two to wrap into, and
        // its continuation rows start under the action, not the key.
        let rows = page.wrapped(30);
        assert_eq!(
            rows,
            vec![
                "Ctrl-Q  quit".to_string(),
                "F10     open the menu bar,".to_string(),
                "        where every item shows".to_string(),
                "        its key".to_string(),
            ]
        );
        assert!(rows.iter().all(|row| row.chars().count() <= 30));
        // Too narrow to wrap into: left whole for the painter to cut.
        assert_eq!(page.wrapped(12), page.lines());
        assert_eq!(super::wrap_words("", 10), vec![String::new()]);
        assert_eq!(
            super::wrap_words("a verylongword b", 6),
            vec!["a".to_string(), "verylongword".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn a_status_sits_in_an_overlay_box_bottom_edge() {
        let theme = Theme::default();
        let area = Rect::new(0, 0, 30, 6);
        let rows = vec![("one".to_string(), Role::Picker)];
        let mut buf = Buffer::empty(area);
        super::paint_list_overlay(
            &theme,
            area,
            "Links",
            &rows,
            0,
            Role::PickerActive,
            "Copied: x",
            &mut buf,
            None,
        );
        let bottom: String = (0..30).map(|x| buf[(x, 5)].symbol().to_string()).collect();
        assert!(bottom.contains("Copied: x"), "{bottom:?}");
        let mut buf = Buffer::empty(area);
        super::paint_list_overlay(
            &theme,
            area,
            "Links",
            &rows,
            0,
            Role::PickerActive,
            "",
            &mut buf,
            None,
        );
        let bottom: String = (0..30).map(|x| buf[(x, 5)].symbol().to_string()).collect();
        assert!(!bottom.contains("Copied"), "{bottom:?}");
    }

    #[test]
    fn a_menu_stays_on_the_screen_whatever_its_size() {
        // On three rows its box hung one below the last, and drawing it
        // panicked.
        let titles = ["File", "Edit"];
        let row = super::MenuRow::Item {
            label: "Open",
            keys: "Ctrl-O",
            check: None,
        };
        let rows = [row; 5];
        for width in 1..20u16 {
            for height in 1..9u16 {
                let screen = Rect::new(0, 0, width, height);
                let area = super::menu_box(screen, 0, &titles, 1, &rows);
                let mut buf = Buffer::empty(screen);
                super::paint_menu(&Theme::default(), area, &rows, 0, &mut buf, None);
            }
        }
    }

    #[test]
    fn the_status_bar_gives_a_message_room_and_a_name_none_it_needs() {
        let bar = |width: u16, message: Option<&str>| -> String {
            let area = Rect::new(0, 0, width, 1);
            let mut buf = Buffer::empty(area);
            let status = super::StatusBar {
                mode: "READ",
                role: Role::ModeRead,
                name: "notes.md",
                message,
                detail: "Ln 1 of 9",
            };
            super::paint_status_bar(&Theme::default(), area, &status, &mut buf, None);
            (0..width)
                .map(|x| buf[(x, 0)].symbol().to_string())
                .collect()
        };
        assert_eq!(bar(30, None), " READ  notes.md     Ln 1 of 9 ");
        assert_eq!(bar(20, None), " READ     Ln 1 of 9 ");
        assert_eq!(bar(30, Some("wrote it")), " READ  wrote it     Ln 1 of 9 ");
        assert_eq!(bar(20, Some("wrote notes.md")), " READ  wrote notes.m");
        assert_eq!(bar(4, None), " REA");
    }
}

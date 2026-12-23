//! What the editor shows: the document rendered line for line, with the
//! cursor's own line as it was typed.
//!
//! The renderer gives every source line its own rows, so the page can be put
//! together a line at a time. Each line shows what the reader would show for
//! it. The cursor's line shows its source instead, because that is what is
//! being typed, in the colours of what it renders to. A line that renders to
//! nothing keeps a row: an empty line is an empty row, a fence is one too
//! until the cursor is in its block, and anything else - a link definition,
//! a list marker with no text yet - is shown as it was typed, since a line
//! that vanished on `Enter` would look lost.
//!
//! A picture has its rows under the line that names it, whichever way the
//! line is shown, so it stays where it is while its name is typed.
//!
//! Nothing here has a cursor position of its own. The text is what is
//! edited; this only says which row and column a place in it is drawn at,
//! and which place a row and column are.

use crate::core::edit::{self, Cursor};
use crate::core::layout::{ImagePlan, LayoutRow, Placement, fit, wrap_row};
use crate::core::model::{RenderedDoc, Role, Row, Span};

/// A document laid out for editing at one width.
#[derive(Debug, Clone)]
pub struct Live {
    text: String,
    width: usize,
    wrap: bool,
    tab_width: usize,
    /// Each source line's rows while the cursor is elsewhere, never none.
    lines: Vec<Vec<LayoutRow>>,
    /// The first row of each line, and the count of all of them, as if no
    /// line were the cursor's.
    starts: Vec<usize>,
    /// The opening and closing line of each fenced block.
    fences: Vec<(usize, usize)>,
    /// The cursor's line, its rows, and the character each one starts at.
    active: usize,
    raw: Vec<LayoutRow>,
    raw_starts: Vec<usize>,
    /// Each picture, by its line; `row` is counted from the line's first
    /// picture row, which comes after all the line's text.
    pictures: Vec<(usize, Placement)>,
    /// How many rows of each line are text, and not a picture's.
    text_rows: Vec<usize>,
}

impl Live {
    /// Lay `doc`, which is `text` rendered, out for editing, with the cursor
    /// on `line`.
    pub fn build(
        doc: &RenderedDoc,
        text: &str,
        width: usize,
        wrap: bool,
        tab_width: usize,
        line: usize,
        plan: Option<&ImagePlan>,
    ) -> Live {
        let source: Vec<&str> = text.split('\n').collect();
        let mut rendered: Vec<Vec<&Row>> = vec![Vec::new(); source.len()];
        for row in doc.rows.iter().filter(|row| !row.blank) {
            let Some(at) = row
                .source_line
                .checked_sub(1)
                .filter(|at| *at < source.len())
            else {
                continue;
            };
            // The rule over the footnotes belongs to the end of the page,
            // and here a definition stays where it was written.
            if source[at].trim_start().starts_with("[^")
                && row
                    .spans
                    .iter()
                    .any(|span| span.role == Role::ThematicBreak)
            {
                continue;
            }
            // A table's divider is drawn from the header's line, and has a
            // line of its own in the source.
            let own = !rendered[at].is_empty() && at + 1 < source.len() && is_divider(row);
            rendered[at + usize::from(own)].push(row);
        }

        let mut pictures: Vec<(usize, Placement)> = Vec::new();
        for image in &doc.images {
            let size = plan.and_then(|plan| Some((plan, *plan.sizes.get(&image.target)?)));
            let line = doc.rows.get(image.row).map(|row| row.source_line);
            let (Some((plan, (px_w, px_h))), Some(line)) = (size, line) else {
                continue;
            };
            let Some(line) = line.checked_sub(1).filter(|line| *line < source.len()) else {
                continue;
            };
            if let Some((cols, rows)) = fit(px_w, px_h, plan.cell, width, plan.max_rows) {
                let above = pictures.iter().filter(|(at, _)| *at == line);
                let placement = Placement {
                    target: image.target.clone(),
                    row: above.map(|(_, picture)| picture.rows).sum(),
                    rows,
                    cols,
                };
                pictures.push((line, placement));
            }
        }

        let mut text_rows = Vec::with_capacity(source.len());
        let mut lines: Vec<Vec<LayoutRow>> = Vec::with_capacity(source.len());
        let mut fence_lines = Vec::new();
        for (index, rows) in rendered.iter().enumerate() {
            let typed = source[index].trim_end_matches('\r');
            let mut out = Vec::new();
            for row in rows {
                let spans: Vec<Span> = row
                    .spans
                    .iter()
                    .map(|span| Span::new(span.role, edit::expand_tabs(&span.text, tab_width)))
                    .collect();
                let split = if wrap && !row.fixed {
                    wrap_row(&spans, width)
                } else {
                    vec![spans]
                };
                out.extend(
                    split
                        .into_iter()
                        .map(|spans| display_row(index, spans, row.fixed || !wrap)),
                );
            }
            if out.is_empty() {
                let spans = match unrendered(typed) {
                    Unrendered::Fence => {
                        fence_lines.push(index);
                        Vec::new()
                    }
                    Unrendered::Nothing => Vec::new(),
                    Unrendered::Underline if index > 0 && is_heading(&lines[index - 1]) => {
                        Vec::new()
                    }
                    // An empty line in a quote keeps the quote's bar.
                    Unrendered::Quote => index
                        .checked_sub(1)
                        .and_then(|before| lines[before].last())
                        .map(|row| {
                            row.spans
                                .iter()
                                .take_while(|span| span.role.is_block_marker())
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default(),
                    Unrendered::Underline | Unrendered::Text => {
                        vec![Span::new(Role::Plain, edit::expand_tabs(typed, tab_width))]
                    }
                };
                let split = if wrap {
                    wrap_row(&spans, width)
                } else {
                    vec![spans]
                };
                out.extend(
                    split
                        .into_iter()
                        .map(|spans| display_row(index, spans, !wrap)),
                );
            }
            text_rows.push(out.len());
            lines.push(out);
        }
        for (line, picture) in &pictures {
            let rows = (0..picture.rows).map(|_| display_row(*line, Vec::new(), true));
            lines[*line].extend(rows);
        }

        let mut starts = Vec::with_capacity(lines.len() + 1);
        let mut at = 0;
        for rows in &lines {
            starts.push(at);
            at += rows.len();
        }
        starts.push(at);
        let fences = fence_lines
            .chunks(2)
            .map(|pair| (pair[0], pair.get(1).copied().unwrap_or(usize::MAX)))
            .collect();
        let mut live = Live {
            text: text.to_string(),
            width,
            wrap,
            tab_width,
            lines,
            starts,
            fences,
            active: 0,
            raw: Vec::new(),
            raw_starts: Vec::new(),
            pictures,
            text_rows,
        };
        live.activate(line);
        live
    }

    /// The text this was built from.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether this was laid out to these measures.
    pub fn fits(&self, width: usize, wrap: bool, tab_width: usize) -> bool {
        (self.width, self.wrap, self.tab_width) == (width, wrap, tab_width)
    }

    /// Show `line` as it was typed, and the one that was as it renders.
    pub fn activate(&mut self, line: usize) {
        let line = line.min(self.lines.len() - 1);
        if line != self.active || self.raw.is_empty() {
            self.active = line;
            self.lay_active();
        }
    }

    /// Take `text` over without rendering it again, if all that changed is
    /// inside the cursor's line. Returns whether it was. What the rest of
    /// the page makes of the change waits until the cursor leaves the line,
    /// which is what keeps typing into a very long file quick.
    pub fn retype(&mut self, text: &str, line: usize) -> bool {
        if line != self.active {
            return false;
        }
        let around = |text: &str| {
            let from = Cursor::new(line, 0).byte_offset(text);
            let to = text[from..].find('\n').map_or(text.len(), |at| from + at);
            (from, to)
        };
        let ((from, to), (new_from, new_to)) = (around(&self.text), around(text));
        if self.text[..from] != text[..new_from] || self.text[to..] != text[new_to..] {
            return false;
        }
        self.text = text.to_string();
        self.lay_active();
        true
    }

    fn lay_active(&mut self) {
        let typed: Vec<char> = edit::line_at(&self.text, self.active).chars().collect();
        // Marks take the heading's colour on a heading, and none elsewhere.
        let rendered = &self.lines[self.active];
        let base = rendered
            .iter()
            .flat_map(|row| &row.spans)
            .map(|span| span.role)
            .find(|role| matches!(role, Role::Heading(_)))
            .unwrap_or(Role::Plain);
        let mut roles = vec![base; typed.len()];
        for (row, places) in rendered.iter().zip(align(rendered, &typed, self.tab_width)) {
            let shown = row
                .spans
                .iter()
                .flat_map(|span| span.text.chars().map(|_| span.role));
            for (role, place) in shown.zip(places) {
                if let Some(place) = place {
                    roles[place] = role;
                }
            }
        }
        self.raw_starts = self.breaks(self.active);
        self.raw = (0..self.raw_starts.len())
            .map(|sub| {
                let from = self.raw_starts[sub];
                let to = self.raw_starts.get(sub + 1).copied();
                let mut spans: Vec<Span> = Vec::new();
                for at in from..to.unwrap_or(typed.len()) {
                    let mut buffer = [0u8; 4];
                    let text =
                        edit::expand_tabs(typed[at].encode_utf8(&mut buffer), self.tab_width);
                    match spans.last_mut() {
                        Some(last) if last.role == roles[at] => last.text.push_str(&text),
                        _ => spans.push(Span::new(roles[at], text)),
                    }
                }
                display_row(self.active, spans, !self.wrap)
            })
            .collect();
        let pictures = &self.lines[self.active][self.text_rows[self.active]..];
        self.raw.extend(pictures.iter().cloned());
    }

    /// The pictures, each at the row it starts on now.
    pub fn pictures(&self) -> impl Iterator<Item = Placement> + '_ {
        self.pictures.iter().map(|(line, picture)| Placement {
            row: self.first_row(*line) + self.text_rows_of(*line) + picture.row,
            ..picture.clone()
        })
    }

    /// How many rows of a line, as it is shown now, are text.
    fn text_rows_of(&self, line: usize) -> usize {
        if line == self.active {
            self.raw_starts.len()
        } else {
            self.text_rows[line]
        }
    }

    /// The character each row of `line` starts at when it is shown as typed.
    fn breaks(&self, line: usize) -> Vec<usize> {
        let typed = edit::line_at(&self.text, line);
        if self.wrap {
            breaks(typed, self.width.max(1), self.tab_width)
        } else {
            vec![0]
        }
    }

    /// How many rows there are.
    pub fn row_count(&self) -> usize {
        self.starts[self.lines.len()] - self.lines[self.active].len() + self.raw.len()
    }

    /// The first row of a source line.
    pub fn first_row(&self, line: usize) -> usize {
        let line = line.min(self.lines.len() - 1);
        if line > self.active {
            self.starts[line] - self.lines[self.active].len() + self.raw.len()
        } else {
            self.starts[line]
        }
    }

    /// The source line a row belongs to, and which of its rows it is.
    /// `None` past the last.
    pub fn locate(&self, row: usize) -> Option<(usize, usize)> {
        if row >= self.row_count() {
            return None;
        }
        let first = self.starts[self.active];
        if row < first {
            return Some(self.locate_rendered(row));
        }
        if row < first + self.raw.len() {
            return Some((self.active, row - first));
        }
        Some(self.locate_rendered(row - self.raw.len() + self.lines[self.active].len()))
    }

    fn locate_rendered(&self, row: usize) -> (usize, usize) {
        let line = self.starts.partition_point(|start| *start <= row) - 1;
        (line, row - self.starts[line])
    }

    /// `count` rows from `from` on, or as many as there are.
    pub fn rows(&self, from: usize, count: usize) -> Vec<LayoutRow> {
        let block = self
            .fences
            .iter()
            .find(|(open, close)| (*open..=*close).contains(&self.active));
        (from..from.saturating_add(count))
            .map_while(|row| self.locate(row))
            .map(|(line, sub)| {
                if line == self.active {
                    return self.raw[sub].clone();
                }
                // The fences show while the cursor is in what they fence.
                if block.is_some_and(|(open, close)| line == *open || line == *close) {
                    let typed = edit::line_at(&self.text, line);
                    let text = edit::expand_tabs(typed, self.tab_width);
                    return display_row(line, vec![Span::new(Role::CodeBlock, text)], true);
                }
                self.lines[line][sub].clone()
            })
            .collect()
    }

    /// The row and column a place on the cursor's line is drawn at.
    pub fn cell_of(&self, cursor: Cursor) -> (usize, usize) {
        let sub = self.raw_starts.partition_point(|from| *from <= cursor.col) - 1;
        let from = self.raw_starts[sub];
        let slice: String = edit::line_at(&self.text, self.active)
            .chars()
            .skip(from)
            .collect();
        let mut column = edit::display_column(&slice, cursor.col - from, self.tab_width);
        if self.wrap {
            column = column.min(self.width.saturating_sub(1));
        }
        (self.starts[self.active] + sub, column)
    }

    /// The place in the text at a row and column of the screen: the
    /// character drawn there, or for a mark the renderer put there the text
    /// after it. Past the end of a row it is the row's end, and past the
    /// last row the end of the text.
    pub fn place_at(&self, row: usize, column: usize) -> Cursor {
        let Some((line, sub)) = self.locate(row) else {
            return edit::move_line_end(&self.text, edit::document_end(&self.text));
        };
        let typed = edit::line_at(&self.text, line);
        let length = typed.chars().count();
        if sub >= self.text_rows_of(line) {
            // On a picture: the end of the line that names it.
            return Cursor::new(line, length);
        }
        if line == self.active {
            return Cursor::new(line, self.place_in(typed, &self.raw_starts, sub, column));
        }
        let rows = &self.lines[line];
        let typed: Vec<char> = typed.chars().collect();
        let places = &align(rows, &typed, self.tab_width)[sub];
        let text: String = rows[sub].spans.iter().map(|s| s.text.as_str()).collect();
        let at = edit::char_at_column(&text, column, self.tab_width);
        let col = places[at.min(places.len())..]
            .iter()
            .flatten()
            .next()
            .copied()
            .or_else(|| {
                let last = places.iter().flatten().next_back()?;
                (sub + 1 < self.text_rows[line]).then_some(last + 1)
            })
            .unwrap_or(length);
        Cursor::new(line, col.min(length))
    }

    /// The character at `column` of row `sub` of a line shown as typed.
    fn place_in(&self, typed: &str, starts: &[usize], sub: usize, column: usize) -> usize {
        let from = starts[sub];
        let slice: String = typed.chars().skip(from).collect();
        let at = from + edit::char_at_column(&slice, column, self.tab_width);
        match starts.get(sub + 1) {
            // The row's last character, not the next row's first.
            Some(next) => at.min(next - 1),
            None => at,
        }
    }

    /// Where the cursor goes `delta` rows down, aiming for `goal`, a column.
    ///
    /// It is counted in the rows lines have as typed, since each line it
    /// comes to is shown that way when it does.
    pub fn step(&self, cursor: Cursor, goal: usize, delta: i32) -> Cursor {
        let mut line = cursor.line.min(self.lines.len() - 1);
        let mut starts = self.breaks(line);
        let mut sub = starts.partition_point(|from| *from <= cursor.col) - 1;
        for _ in 0..delta.unsigned_abs() {
            if delta > 0 {
                if sub + 1 < starts.len() {
                    sub += 1;
                } else if line + 1 < self.lines.len() {
                    line += 1;
                    starts = self.breaks(line);
                    sub = 0;
                } else {
                    break;
                }
            } else if sub > 0 {
                sub -= 1;
            } else if line > 0 {
                line -= 1;
                starts = self.breaks(line);
                sub = starts.len() - 1;
            } else {
                break;
            }
        }
        let typed = edit::line_at(&self.text, line);
        Cursor::new(line, self.place_in(typed, &starts, sub, goal))
    }

    /// The columns of a row that a selection covers, the second one past the
    /// last, or `usize::MAX` when it runs on to the next line. `from` and
    /// `to` are the selection's first and last characters.
    pub fn selected(&self, row: usize, from: Cursor, to: Cursor) -> Option<(usize, usize)> {
        let (line, sub) = self.locate(row)?;
        if line < from.line || line > to.line || sub >= self.text_rows_of(line) {
            return None;
        }
        let low = if line == from.line { from.col } else { 0 };
        let high = (line == to.line).then_some(to.col);
        if low == 0 && high.is_none() {
            return Some((0, usize::MAX));
        }
        let typed: Vec<char> = edit::line_at(&self.text, line).chars().collect();
        let (shown, places, last) = if line == self.active {
            let until = self.raw_starts.get(sub + 1).copied();
            let range = self.raw_starts[sub]..until.unwrap_or(typed.len());
            let places = range.clone().map(Some).collect();
            let shown: String = typed[range].iter().collect();
            (shown, places, until.is_none())
        } else {
            let rows = &self.lines[line];
            let places = align(rows, &typed, self.tab_width).swap_remove(sub);
            let shown = rows[sub].spans.iter().map(|s| s.text.as_str()).collect();
            (shown, places, sub + 1 == self.text_rows[line])
        };
        let column = |at: usize| edit::display_column(&shown, at, self.tab_width);
        let first = places
            .iter()
            .position(|place| place.is_some_and(|place| place >= low));
        match high {
            None => match first {
                Some(first) => Some((column(first), usize::MAX)),
                // The end of the line alone.
                None => last.then(|| (column(places.len()), usize::MAX)),
            },
            Some(high) => {
                let end = places
                    .iter()
                    .rposition(|place| place.is_some_and(|place| place <= high))?;
                let first = first.filter(|first| *first <= end)?;
                Some((column(first), column(end + 1)))
            }
        }
    }
}

fn display_row(line: usize, spans: Vec<Span>, fixed: bool) -> LayoutRow {
    LayoutRow {
        logical: line,
        source_line: line + 1,
        blank: spans.is_empty(),
        spans,
        fixed,
    }
}

/// What a line with no rows of its own in the document is.
enum Unrendered {
    /// Empty, or only a delimiter: it is there, with nothing to show.
    Nothing,
    Fence,
    /// `---` or `===` under a heading.
    Underline,
    /// An empty line inside a quote.
    Quote,
    Text,
}

fn unrendered(typed: &str) -> Unrendered {
    let trimmed = typed.trim();
    let inner = trimmed.trim_start_matches(['>', ' ', '\t']);
    let inner = match inner.split_once(' ') {
        Some((mark, rest)) if is_list_mark(mark) => rest.trim_start(),
        _ => inner,
    };
    if trimmed.is_empty() || trimmed == "---" || inner == "$$" {
        Unrendered::Nothing
    } else if inner.is_empty() {
        Unrendered::Quote
    } else if inner.starts_with("```") || inner.starts_with("~~~") {
        Unrendered::Fence
    } else if inner.chars().all(|c| c == '-') || inner.chars().all(|c| c == '=') {
        Unrendered::Underline
    } else {
        Unrendered::Text
    }
}

fn is_list_mark(mark: &str) -> bool {
    matches!(mark, "-" | "*" | "+")
        || mark
            .strip_suffix(['.', ')'])
            .is_some_and(|number| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()))
}

fn is_heading(rows: &[LayoutRow]) -> bool {
    rows.iter()
        .flat_map(|row| &row.spans)
        .any(|span| matches!(span.role, Role::Heading(_)))
}

/// Whether a row is the line under a table's header. An embedded file's is
/// not: all of its rows are the one line that embeds it.
fn is_divider(row: &Row) -> bool {
    let mut dashes = false;
    for span in &row.spans {
        match span.role {
            Role::Table if span.text.chars().all(|c| matches!(c, '|' | '-' | ' ')) => {
                dashes |= span.text.contains('-');
            }
            Role::BlockQuote | Role::Callout(_) => {}
            _ => return false,
        }
    }
    dashes
}

/// Where a line breaks to fit `width` columns with every character kept: the
/// character each row starts at. A row ends after a space where it has one.
/// A line that fills its last row gets an empty one, for the caret.
fn breaks(typed: &str, width: usize, tab_width: usize) -> Vec<usize> {
    let mut starts = vec![0];
    let (mut column, mut after_space) = (0, None);
    let clusters: Vec<_> = edit::clusters(typed, tab_width).collect();
    let characters: Vec<char> = typed.chars().collect();
    for &(at, count, wide) in &clusters {
        let from = starts[starts.len() - 1];
        let space = matches!(characters[at], ' ' | '\t');
        if column + wide > width && at > from {
            if space {
                // A space hangs past the edge rather than starting a row.
                starts.push(at + count);
                (column, after_space) = (0, None);
                continue;
            }
            let next = after_space.take().unwrap_or(at);
            starts.push(next);
            column = clusters
                .iter()
                .filter(|(start, _, _)| (next..at).contains(start))
                .map(|(_, _, wide)| wide)
                .sum();
        }
        column += wide;
        if space {
            after_space = Some(at + count);
        }
    }
    if column >= width && starts[starts.len() - 1] < characters.len() {
        starts.push(characters.len());
    }
    starts
}

/// For every character of a line's rendered rows, the character of its
/// source that it is, or `None` for one the renderer put there.
///
/// Rendering only takes marks away and puts its own in their place, so what
/// is left is in the order it was typed and is found by looking ahead.
fn align(rows: &[LayoutRow], typed: &[char], tab_width: usize) -> Vec<Vec<Option<usize>>> {
    let mut at = 0;
    let mut in_tab = 0;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let mut places: Vec<Option<usize>> = Vec::new();
        for span in &row.spans {
            let shown: Vec<char> = span.text.chars().collect();
            // The renderer's own marks: go past what they stand for.
            let past = match span.role {
                Role::ListBullet => Some(&['-', '*', '+'][..]),
                Role::ListNumber => Some(&['.', ')'][..]),
                Role::TaskList | Role::Footnote => Some(&[']'][..]),
                Role::FootnoteDef => Some(&[':'][..]),
                Role::ImagePlaceholder => Some(&[')'][..]),
                Role::BlockQuote | Role::Callout(_) => Some(&['>'][..]),
                Role::ThematicBreak | Role::Embed => Some(&[][..]),
                _ => None,
            };
            if let Some(marks) = past {
                places.extend(shown.iter().map(|_| None));
                if let Some(found) = typed[at..].iter().position(|c| marks.contains(c)) {
                    at += found + 1;
                }
                continue;
            }
            let mut from = 0;
            while from < shown.len() {
                if shown[from].is_whitespace() {
                    let here = typed.get(at).filter(|c| c.is_whitespace());
                    places.push(here.map(|_| at));
                    if let Some(c) = here {
                        in_tab += 1;
                        if *c != '\t' || in_tab >= tab_width.max(1) {
                            (at, in_tab) = (at + 1, 0);
                        }
                    }
                    from += 1;
                    continue;
                }
                in_tab = 0;
                let word = shown[from..]
                    .iter()
                    .position(|c| c.is_whitespace())
                    .map_or(&shown[from..], |end| &shown[from..from + end]);
                if let Some(found) = typed[at..].windows(word.len()).position(|w| w == word) {
                    at += found;
                    places.extend((at..at + word.len()).map(Some));
                    at += word.len();
                } else {
                    // Broken up in the source, by a backslash or an entity.
                    for c in word {
                        let near = typed[at..].iter().take(8).position(|t| t == c);
                        places.push(near.map(|near| at + near));
                        at += near.map_or(0, |near| near + 1);
                    }
                }
                from += word.len();
            }
            // Past a link's address, which may hold what comes after it.
            if span.role == Role::Link
                && typed[at..].starts_with(&[']', '('])
                && let Some(close) = typed[at..].iter().position(|c| *c == ')')
            {
                at += close + 1;
            }
        }
        out.push(places);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::md;

    fn live(text: &str, width: usize, line: usize) -> Live {
        Live::build(&md::render(text), text, width, true, 4, line, None)
    }

    fn shown(live: &Live) -> Vec<String> {
        live.rows(0, usize::MAX)
            .iter()
            .map(|row| row.spans.iter().map(|span| span.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn plain_lines_have_a_row_each() {
        let text: String = (1..=5).map(|n| format!("line {n}\n")).collect();
        for line in 0..6 {
            let live = live(&text, 40, line);
            assert_eq!(
                shown(&live),
                ["line 1", "line 2", "line 3", "line 4", "line 5", ""]
            );
            assert_eq!(live.cell_of(Cursor::new(line, 0)), (line, 0));
        }
    }

    #[test]
    fn pictures_have_rows_under_their_line_wherever_the_cursor_is() {
        let text = "a\n![x](x.png) and ![y](y.png)\nb\n";
        let plan = ImagePlan {
            cell: (10, 20),
            max_rows: 9,
            sizes: ["x.png", "y.png"]
                .map(|name| (name.to_string(), (100, 100)))
                .into(),
        };
        let doc = md::render(text);
        for line in 0..4 {
            let live = Live::build(&doc, text, 40, true, 4, line, Some(&plan));
            assert_eq!(live.row_count(), 4 + 10);
            let at: Vec<usize> = live.pictures().map(|picture| picture.row).collect();
            assert_eq!(at, [2, 7]);
            assert_eq!(live.first_row(2), 12);
            // A place on a picture is the end of the line that names it.
            for row in 2..12 {
                assert_eq!(live.place_at(row, 5), Cursor::new(1, 27));
                assert_eq!(
                    live.selected(row, Cursor::new(0, 0), Cursor::new(3, 0)),
                    None
                );
            }
            assert_eq!(live.place_at(12, 0), Cursor::new(2, 0));
        }
    }

    #[test]
    fn a_heading_renders_once_the_cursor_is_off_its_line() {
        assert_eq!(shown(&live("# Title", 40, 0)), ["# Title"]);
        let off = live("# Title\n", 40, 1);
        assert_eq!(shown(&off), ["Title", ""]);
        // While it is typed it has the colours it will have.
        let on = live("# Title", 40, 0);
        assert!(
            on.rows(0, 1)[0]
                .spans
                .iter()
                .all(|span| span.role == Role::Heading(1))
        );
    }

    #[test]
    fn every_blank_line_has_a_row() {
        assert_eq!(
            shown(&live("# T\n\n\n\npara\n\n", 40, 6)),
            ["T", "", "", "", "para", "", ""]
        );
    }

    #[test]
    fn lists_quotes_and_marks_render_around_the_cursor() {
        let text = "- one\n- two **b**\n  - deep\n\n> quote\n>\n> more\n\n1. x\n";
        let rows = shown(&live(text, 40, 9));
        assert_eq!(rows.len(), 10);
        assert!(
            rows.iter()
                .all(|row| !row.contains("**") && !row.contains("- ")),
            "{rows:?}"
        );
        assert!(!rows[5].is_empty(), "the quote's bar goes on: {rows:?}");
        // A mark with nothing after it yet stays in sight.
        let rows = shown(&live("- a\n[x]: http://example.com\n\n[y]: /z\n", 40, 0));
        assert_eq!(rows[3], "[y]: /z");
    }

    #[test]
    fn a_fence_shows_only_while_the_cursor_is_in_its_block() {
        let text = "a\n\n```rust\nlet x = 1;\n```\n\nb\n";
        assert_eq!(shown(&live(text, 40, 0))[2], "");
        for line in 2..=4 {
            let rows = shown(&live(text, 40, line));
            assert_eq!((rows[2].as_str(), rows[4].as_str()), ("```rust", "```"));
        }
    }

    #[test]
    fn a_table_keeps_a_row_for_every_line() {
        let text = "| a | b |\n|---|---|\n| 1 | 2 |\n\nend\n";
        let rows = shown(&live(text, 40, 5));
        assert_eq!(rows.len(), 6, "{rows:?}");
        assert!(rows[1].contains('-') && rows[2].contains('1'), "{rows:?}");
        assert_eq!(rows[4], "end");
        assert_eq!(shown(&live(text, 40, 1))[1], "|---|---|");
    }

    #[test]
    fn a_long_line_wraps_as_typed_with_every_character_kept() {
        let text = "alpha **beta** gamma delta";
        let live = live(text, 12, 0);
        let rows = shown(&live);
        assert!(rows.len() > 1);
        assert_eq!(rows.concat(), text);
        // Every place in it is drawn somewhere, and is found again there.
        for col in 0..=text.len() {
            let (row, column) = live.cell_of(Cursor::new(0, col));
            assert!(column < 12);
            if column < 11 {
                assert_eq!(live.place_at(row, column), Cursor::new(0, col));
            }
        }
    }

    #[test]
    fn the_cursors_line_keeps_its_spacing_and_its_tabs_have_their_width() {
        assert_eq!(shown(&live("  a    b", 40, 0)), ["  a    b"]);
        assert_eq!(shown(&live("\tcode", 40, 0)), ["    code"]);
        assert_eq!(shown(&live("x\n\t\t", 40, 1))[1], "        ");
    }

    #[test]
    fn up_and_down_keep_the_column_past_a_short_line() {
        let live = live("abcdef\nab\nabcdef", 40, 0);
        assert_eq!(live.step(Cursor::new(0, 5), 5, 1), Cursor::new(1, 2));
        assert_eq!(live.step(Cursor::new(0, 5), 5, 2), Cursor::new(2, 5));
        assert_eq!(live.step(Cursor::new(0, 1), 1, -1), Cursor::new(0, 1));
        assert_eq!(live.step(Cursor::new(2, 1), 1, 1), Cursor::new(2, 1));
    }

    #[test]
    fn up_and_down_go_through_the_rows_of_a_wrapped_line() {
        let live = live("aaaa bbbb cccc\nx", 5, 0);
        let down = live.step(Cursor::new(0, 2), 2, 1);
        assert_eq!(down, Cursor::new(0, 7));
        assert_eq!(live.step(down, 2, -1), Cursor::new(0, 2));
        assert_eq!(live.step(down, 2, 9), Cursor::new(1, 1));
    }

    #[test]
    fn a_click_on_rendered_text_finds_the_character_it_came_from() {
        let text = "end\n- some **bold** and [link](http://x.y) `code`\n";
        let live = live(text, 80, 0);
        let row = &shown(&live)[1];
        let typed: Vec<char> = edit::line_at(text, 1).chars().collect();
        for word in ["some", "bold", "and", "link", "code"] {
            let column = row[..row.find(word).expect("shown")].chars().count();
            let place = live.place_at(1, column);
            let found: String = typed[place.col..place.col + word.len()].iter().collect();
            assert_eq!(found, word, "in {row:?}");
        }
        assert_eq!(live.place_at(1, 79), Cursor::new(1, typed.len()));
        assert_eq!(live.place_at(99, 0), Cursor::new(2, 0));
    }

    #[test]
    fn a_selection_covers_the_rendered_words_it_holds() {
        let text = "x\na **bold** b\ny";
        let live = live(text, 80, 0);
        // From the `b` of bold to its `d`.
        let (from, to) = (Cursor::new(1, 4), Cursor::new(1, 7));
        assert_eq!(live.selected(1, from, to), Some((2, 6)));
        assert_eq!(live.selected(0, from, to), None);
        assert_eq!(
            live.selected(1, Cursor::new(0, 0), Cursor::new(2, 0)),
            Some((0, usize::MAX))
        );
    }

    #[test]
    fn typing_in_a_line_can_wait_for_the_rest_to_render() {
        let mut live = live("one\ntwo\nthree", 40, 1);
        assert!(live.retype("one\ntwo!\nthree", 1));
        assert_eq!(shown(&live), ["one", "two!", "three"]);
        assert!(!live.retype("one\ntwo!\n\nthree", 1), "a new line renders");
        assert!(
            !live.retype("One\ntwo!\nthree", 1),
            "so does a change elsewhere"
        );
    }
}

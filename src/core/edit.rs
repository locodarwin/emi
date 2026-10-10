//! Editing primitives over the raw markdown source.
//!
//! The rendered view and the editor share one source string (the app layer's
//! buffer text): every edit rewrites that string and the rendered view is
//! re-derived from it, never from disk. Nothing here touches a terminal, so the
//! whole editing model is unit-testable headless.
//!
//! A [`Cursor`] is a 0-based line plus a 0-based **char** column within that
//! line. Columns are char offsets rather than byte offsets, so a line holding
//! wide characters still resolves correctly; splicing goes through
//! [`Cursor::byte_offset`], which always lands on a char boundary.

use crate::core::model::{RenderedDoc, Role, Row, Span};

/// A position in the source text: 0-based line, 0-based char column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cursor {
    pub line: usize,
    pub col: usize,
}

impl Cursor {
    pub fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }

    /// Pull the cursor back inside the text: no line past the end, no column
    /// past the end of its line.
    pub fn clamp(self, text: &str) -> Cursor {
        let line = self.line.min(line_count(text).saturating_sub(1));
        let col = self.col.min(line_at(text, line).chars().count());
        Cursor { line, col }
    }

    /// Byte offset of the cursor, always on a char boundary.
    pub fn byte_offset(self, text: &str) -> usize {
        let cursor = self.clamp(text);
        let mut offset = 0usize;
        for (index, line) in text.split('\n').enumerate() {
            if index == cursor.line {
                return offset + advance(line, cursor.col);
            }
            offset += line.len() + 1;
        }
        text.len()
    }

    /// The cursor for a byte offset, clamping back into the text. Offsets that
    /// are not on a char boundary are pulled back to the enclosing boundary.
    pub fn from_byte(text: &str, offset: usize) -> Cursor {
        let offset = floor_boundary(text, offset.min(text.len()));
        let before = &text[..offset];
        let line = before.matches('\n').count();
        let line_start = before.rfind('\n').map_or(0, |index| index + 1);
        let col = text[line_start..offset].chars().count();
        Cursor { line, col }
    }
}

/// Number of lines in `text`. A trailing newline yields a final empty line, as
/// in any editor: `"a\nb\n"` is three lines.
pub fn line_count(text: &str) -> usize {
    text.split('\n').count()
}

/// The text of one 0-based line, or `""` past the end.
pub fn line_at(text: &str, line: usize) -> &str {
    text.split('\n').nth(line).unwrap_or("")
}

/// Byte length of the first `chars` characters of `line`.
fn advance(line: &str, chars: usize) -> usize {
    let mut offset = 0usize;
    for ch in line.chars().take(chars) {
        offset += ch.len_utf8();
    }
    offset
}

/// The largest byte offset `<= offset` that sits on a char boundary.
fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut at = offset;
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

// -- motions -----------------------------------------------------------------

/// Left by one char, wrapping to the end of the previous line.
pub fn move_left(text: &str, cursor: Cursor) -> Cursor {
    let cursor = cursor.clamp(text);
    if cursor.col > 0 {
        return Cursor::new(cursor.line, cursor.col - 1);
    }
    if cursor.line == 0 {
        return cursor;
    }
    let previous = line_at(text, cursor.line - 1);
    Cursor::new(cursor.line - 1, previous.chars().count())
}

/// Right by one char, wrapping to the start of the next line. In insert mode
/// the caller wants to stop *before* the newline; `move_right` crosses it,
/// which is the normal-mode behaviour.
pub fn move_right(text: &str, cursor: Cursor) -> Cursor {
    let cursor = cursor.clamp(text);
    let line = line_at(text, cursor.line);
    if cursor.col < line.chars().count() {
        return Cursor::new(cursor.line, cursor.col + 1);
    }
    if cursor.line + 1 >= line_count(text) {
        return cursor;
    }
    Cursor::new(cursor.line + 1, 0)
}

/// Down (`delta > 0`) or up, keeping the goal column so that moving through a
/// short line and back lands where the cursor started. Returns the new cursor
/// and the goal column to use next time.
pub fn move_vertical(text: &str, cursor: Cursor, goal: usize, delta: i32) -> (Cursor, usize) {
    let cursor = cursor.clamp(text);
    let goal = goal.max(cursor.col);
    let last = line_count(text).saturating_sub(1);
    let line = (cursor.line as i32 + delta).clamp(0, last as i32) as usize;
    let col = goal.min(line_at(text, line).chars().count());
    (Cursor::new(line, col), goal)
}

/// Start of the line.
pub fn move_line_start(cursor: Cursor) -> Cursor {
    Cursor::new(cursor.line, 0)
}

/// One past the last char of the line, where a cursor rests at end of line.
pub fn move_line_end(text: &str, cursor: Cursor) -> Cursor {
    let cursor = cursor.clamp(text);
    Cursor::new(cursor.line, line_at(text, cursor.line).chars().count())
}

// -- edits -------------------------------------------------------------------

/// Insert `s` at the cursor and return the new text and cursor. `s` may
/// contain newlines; the cursor lands after the inserted text either way.
pub fn insert_text(text: &str, cursor: Cursor, s: &str) -> (String, Cursor) {
    let cursor = cursor.clamp(text);
    let at = cursor.byte_offset(text);
    let mut out = String::with_capacity(text.len() + s.len());
    out.push_str(&text[..at]);
    out.push_str(s);
    out.push_str(&text[at..]);
    let next = Cursor::from_byte(&out, at + s.len());
    (out, next)
}

/// Delete the char before the cursor, joining the previous line when the cursor
/// sits at column zero.
pub fn backspace(text: &str, cursor: Cursor) -> (String, Cursor) {
    let cursor = cursor.clamp(text);
    let at = cursor.byte_offset(text);
    if at == 0 {
        return (text.to_string(), cursor);
    }
    let from = floor_boundary(text, at - 1);
    splice(text, from, at)
}

/// Delete the char under the cursor, joining the next line when the cursor sits
/// at end of line.
pub fn delete_forward(text: &str, cursor: Cursor) -> (String, Cursor) {
    let cursor = cursor.clamp(text);
    let at = cursor.byte_offset(text);
    if at >= text.len() {
        return (text.to_string(), cursor);
    }
    let to = at + text[at..].chars().next().map_or(0, char::len_utf8);
    splice(text, at, to)
}

/// Replace `from..to` (byte offsets) with nothing, returning the new text and a
/// cursor resting at `from`.
fn splice(text: &str, from: usize, to: usize) -> (String, Cursor) {
    let mut out = String::with_capacity(text.len() + (to - from));
    out.push_str(&text[..from]);
    out.push_str(&text[to..]);
    let cursor = Cursor::from_byte(&out, from);
    (out, cursor)
}

// -- the editor's view of the source ----------------------------------------

/// Build a display document from the raw source, one row per line, for the
/// editor to paint.
///
/// The rows are marked `fixed` on purpose: `Layout`'s soft wrapper rebuilds a
/// line from whitespace-delimited words joined by single spaces, which would
/// silently rewrite the author's spacing on screen. An editor has to show the
/// source verbatim, so long lines pan horizontally (`h`/`l`) instead of
/// wrapping. Every row therefore maps to exactly one source line and one row,
/// which also makes the cursor's column land on the cell it names.
pub fn source_doc(text: &str) -> RenderedDoc {
    let lines: Vec<&str> = text.split('\n').collect();
    let rows = lines
        .iter()
        .enumerate()
        .map(|(index, line)| Row {
            spans: if line.is_empty() {
                Vec::new()
            } else {
                vec![Span::new(Role::Plain, *line)]
            },
            source_line: index + 1,
            blank: line.is_empty(),
            fixed: true,
        })
        .collect();
    RenderedDoc {
        rows,
        headings: Vec::new(),
        links: Vec::new(),
        total_source_lines: lines.len(),
        source_lines: lines.into_iter().map(str::to_string).collect(),
        has_frontmatter: false,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Cursor, backspace, delete_forward, insert_text, line_at, line_count, move_left,
        move_line_end, move_line_start, move_right, move_vertical, source_doc,
    };
    use crate::core::model::Role;

    #[test]
    fn line_count_treats_a_trailing_newline_as_an_empty_last_line() {
        assert_eq!(line_count(""), 1);
        assert_eq!(line_count("a"), 1);
        assert_eq!(line_count("a\nb"), 2);
        assert_eq!(line_count("a\n"), 2);
        assert_eq!(line_count("a\nb\n"), 3);
    }

    #[test]
    fn byte_offset_walks_chars_not_bytes() {
        // "é" is two bytes, so a byte-based column would land mid-character.
        let text = "héllo\nnext";
        assert_eq!(Cursor::new(0, 1).byte_offset(text), 1);
        assert_eq!(Cursor::new(0, 2).byte_offset(text), 3);
        assert_eq!(Cursor::new(1, 0).byte_offset(text), 7);
    }

    #[test]
    fn from_byte_and_byte_offset_round_trip() {
        let text = "one\ntwo\nthrée";
        for (line, col) in [(0, 0), (0, 3), (1, 0), (2, 5)] {
            let cursor = Cursor::new(line, col);
            assert_eq!(Cursor::from_byte(text, cursor.byte_offset(text)), cursor);
        }
    }

    #[test]
    fn from_byte_pulls_a_split_offset_back_to_a_boundary() {
        let text = "é";
        // Offset 1 is inside the two-byte character.
        assert_eq!(Cursor::from_byte(text, 1), Cursor::new(0, 0));
    }

    #[test]
    fn clamp_pulls_past_the_end_back_inside() {
        let text = "ab\ncd";
        assert_eq!(Cursor::new(9, 9).clamp(text), Cursor::new(1, 2));
        assert_eq!(Cursor::new(0, 9).clamp(text), Cursor::new(0, 2));
    }

    #[test]
    fn insert_text_places_the_char_and_advances() {
        let (text, cursor) = insert_text("ac", Cursor::new(0, 1), "b");
        assert_eq!(text, "abc");
        assert_eq!(cursor, Cursor::new(0, 2));
    }

    #[test]
    fn insert_text_can_add_a_line() {
        let (text, cursor) = insert_text("ab", Cursor::new(0, 1), "\n");
        assert_eq!(text, "a\nb");
        assert_eq!(cursor, Cursor::new(1, 0));
    }

    #[test]
    fn insert_text_at_end_appends() {
        let (text, cursor) = insert_text("ab", Cursor::new(0, 2), "c");
        assert_eq!(text, "abc");
        assert_eq!(cursor, Cursor::new(0, 3));
    }

    #[test]
    fn insert_text_keeps_wide_characters_intact() {
        let (text, cursor) = insert_text("aé", Cursor::new(0, 1), "x");
        assert_eq!(text, "axé");
        assert_eq!(cursor, Cursor::new(0, 2));
    }

    #[test]
    fn backspace_removes_the_char_before() {
        let (text, cursor) = backspace("abc", Cursor::new(0, 2));
        assert_eq!(text, "ac");
        assert_eq!(cursor, Cursor::new(0, 1));
    }

    #[test]
    fn backspace_at_column_zero_joins_the_previous_line() {
        let (text, cursor) = backspace("ab\ncd", Cursor::new(1, 0));
        assert_eq!(text, "abcd");
        assert_eq!(cursor, Cursor::new(0, 2));
    }

    #[test]
    fn backspace_at_the_very_start_does_nothing() {
        let (text, cursor) = backspace("ab", Cursor::new(0, 0));
        assert_eq!(text, "ab");
        assert_eq!(cursor, Cursor::new(0, 0));
    }

    #[test]
    fn delete_forward_removes_the_char_under_and_joins_lines() {
        let (text, _) = delete_forward("abc", Cursor::new(0, 1));
        assert_eq!(text, "ac");
        let (text, cursor) = delete_forward("ab\ncd", Cursor::new(0, 2));
        assert_eq!(text, "abcd");
        assert_eq!(cursor, Cursor::new(0, 2));
    }

    #[test]
    fn horizontal_motion_wraps_across_lines() {
        let text = "ab\ncd";
        assert_eq!(move_right(text, Cursor::new(0, 2)), Cursor::new(1, 0));
        assert_eq!(move_left(text, Cursor::new(1, 0)), Cursor::new(0, 2));
        // Stops at the ends instead of wrapping off the document.
        assert_eq!(move_left(text, Cursor::new(0, 0)), Cursor::new(0, 0));
        assert_eq!(move_right(text, Cursor::new(1, 2)), Cursor::new(1, 2));
    }

    #[test]
    fn vertical_motion_remembers_the_goal_column() {
        let text = "abcd\nx\nefgh";
        // Aim at column 3, but line 1 only has one char.
        let (short, goal) = move_vertical(text, Cursor::new(0, 3), 0, 1);
        assert_eq!(short, Cursor::new(1, 1));
        assert_eq!(goal, 3);
        // Coming back down returns to column 3.
        let (back, _) = move_vertical(text, short, goal, 1);
        assert_eq!(back, Cursor::new(2, 3));
    }

    #[test]
    fn vertical_motion_stops_at_the_first_and_last_line() {
        let text = "ab\ncd";
        assert_eq!(
            move_vertical(text, Cursor::new(0, 1), 0, -1).0,
            Cursor::new(0, 1)
        );
        assert_eq!(
            move_vertical(text, Cursor::new(1, 1), 0, 1).0,
            Cursor::new(1, 1)
        );
    }

    #[test]
    fn line_home_and_end() {
        let text = "hello\nx";
        assert_eq!(move_line_end(text, Cursor::new(0, 0)), Cursor::new(0, 5));
        assert_eq!(move_line_start(Cursor::new(0, 3)), Cursor::new(0, 0));
    }

    #[test]
    fn source_doc_gives_one_fixed_row_per_source_line() {
        let text = "# Title\n\n- [ ] task\n";
        let doc = source_doc(text);
        // A trailing newline means a final empty line.
        assert_eq!(doc.rows.len(), 4);
        assert_eq!(doc.total_source_lines, 4);
        for (index, row) in doc.rows.iter().enumerate() {
            assert!(row.fixed, "editor rows must never soft-wrap");
            assert_eq!(row.source_line, index + 1);
        }
        assert_eq!(doc.rows[0].spans[0].text, "# Title");
        assert_eq!(doc.rows[0].spans[0].role, Role::Plain);
        assert!(doc.rows[1].blank);
    }

    #[test]
    fn source_doc_preserves_spacing_that_soft_wrap_would_collapse() {
        // The layout wrapper joins words with one space; the editor must not.
        let doc = source_doc("a    b\n");
        let joined: String = doc.rows[0].spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "a    b");
    }

    #[test]
    fn source_doc_rows_round_trip_to_the_original_lines() {
        let text = "  leading\n\ttab\n\nplain";
        let doc = source_doc(text);
        let rebuilt: Vec<String> = doc
            .rows
            .iter()
            .map(|row| row.spans.iter().map(|s| s.text.as_str()).collect())
            .collect();
        assert_eq!(rebuilt.join("\n"), text);
        assert_eq!(line_count(text), doc.rows.len());
        assert_eq!(line_at(text, 1), "\ttab");
    }
}

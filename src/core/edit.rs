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
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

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

/// Left by one grapheme cluster, wrapping to the end of the previous line.
/// A cluster rather than a character, so the cursor never lands between
/// the parts of a family emoji or on a combining mark.
pub fn move_left(text: &str, cursor: Cursor) -> Cursor {
    let cursor = cursor.clamp(text);
    if cursor.col > 0 {
        let line = line_at(text, cursor.line);
        let start = clusters(line, 1)
            .map(|(start, _, _)| start)
            .take_while(|&start| start < cursor.col)
            .last()
            .unwrap_or(0);
        return Cursor::new(cursor.line, start);
    }
    if cursor.line == 0 {
        return cursor;
    }
    let previous = line_at(text, cursor.line - 1);
    Cursor::new(cursor.line - 1, previous.chars().count())
}

/// Right by one grapheme cluster, wrapping to the start of the next line.
/// In insert mode the caller wants to stop *before* the newline;
/// `move_right` crosses it, which is the normal-mode behavior.
pub fn move_right(text: &str, cursor: Cursor) -> Cursor {
    let cursor = cursor.clamp(text);
    let line = line_at(text, cursor.line);
    let count = line.chars().count();
    if cursor.col < count {
        let next = clusters(line, 1)
            .map(|(start, _, _)| start)
            .find(|&start| start > cursor.col)
            .unwrap_or(count);
        return Cursor::new(cursor.line, next);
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

// -- word motions -----------------------------------------------------------

/// Classify a character for word motions: 0 whitespace, 1 word character,
/// 2 punctuation. Punctuation forms its own word, so `foo.bar` has three.
fn word_class(ch: char) -> u8 {
    if ch.is_whitespace() {
        0
    } else if ch.is_alphanumeric() || ch == '_' {
        1
    } else {
        2
    }
}

/// The characters of one line, for column-indexed work.
fn chars_of(text: &str, line: usize) -> Vec<char> {
    line_at(text, line).chars().collect()
}

/// The start of the next line, or the cursor unchanged at the last line.
fn next_line_start(text: &str, cursor: Cursor) -> Cursor {
    if cursor.line + 1 < line_count(text) {
        Cursor::new(cursor.line + 1, 0)
    } else {
        cursor.clamp(text)
    }
}

/// `w`: the start of the next word, skipping the current word and the
/// whitespace after it.
pub fn word_start(text: &str, cursor: Cursor) -> Cursor {
    let cursor = cursor.clamp(text);
    let line = chars_of(text, cursor.line);
    let n = line.len();
    let mut i = cursor.col.min(n);
    if i < n && word_class(line[i]) == 0 {
        // Already on whitespace: the next word starts after the run.
        while i < n && word_class(line[i]) == 0 {
            i += 1;
        }
    } else {
        // On a word character: leave the run of that class, so `foo.bar` is
        // three words rather than one, then cross any whitespace.
        let class = if i < n { word_class(line[i]) } else { 0 };
        while i < n && word_class(line[i]) == class {
            i += 1;
        }
        while i < n && word_class(line[i]) == 0 {
            i += 1;
        }
    }
    if i >= n {
        // Past the last word on the line: continue on the next one.
        return next_line_start(text, cursor);
    }
    Cursor::new(cursor.line, i)
}

/// The run of one `word_class` around the cursor, as a start and an
/// exclusive end on the cursor's line: what a double-click selects. On
/// whitespace it is the whitespace, on `..` the punctuation, so it carves
/// the line the way `word_start` and `word_prev` do. Past the end of the
/// line it is empty.
pub fn word_bounds(text: &str, cursor: Cursor) -> (Cursor, Cursor) {
    let cursor = cursor.clamp(text);
    let line = chars_of(text, cursor.line);
    let n = line.len();
    let i = cursor.col.min(n);
    if i >= n {
        return (cursor, cursor);
    }
    let class = word_class(line[i]);
    let mut from = i;
    while from > 0 && word_class(line[from - 1]) == class {
        from -= 1;
    }
    let mut to = i + 1;
    while to < n && word_class(line[to]) == class {
        to += 1;
    }
    (Cursor::new(cursor.line, from), Cursor::new(cursor.line, to))
}

/// A whole line as a start and an exclusive end: the next line's start,
/// so the newline is in and cutting the span takes the line out whole, or
/// the end of the text on its last line, which has no newline to take.
/// `Cursor::new(line + 1, 0).clamp(text)` was that until the last line,
/// where the clamp pulled it back to column zero and the span was empty.
pub fn line_span(text: &str, line: usize) -> (Cursor, Cursor) {
    let line = line.min(line_count(text).saturating_sub(1));
    let end = if line + 1 < line_count(text) {
        Cursor::new(line + 1, 0)
    } else {
        Cursor::new(line, line_at(text, line).chars().count())
    };
    (Cursor::new(line, 0), end)
}

/// `b`: the start of the previous word.
pub fn word_prev(text: &str, cursor: Cursor) -> Cursor {
    let cursor = cursor.clamp(text);
    if cursor.col == 0 {
        return move_left(text, cursor);
    }
    let line = chars_of(text, cursor.line);
    let mut i = cursor.col.min(line.len());
    while i > 0 && word_class(line[i - 1]) == 0 {
        i -= 1;
    }
    while i > 0 && word_class(line[i - 1]) != 0 {
        i -= 1;
    }
    Cursor::new(cursor.line, i)
}

/// `e`: the last character of the current word, or of the next one when the
/// cursor is on whitespace or past the end of a word.
pub fn word_last(text: &str, cursor: Cursor) -> Cursor {
    let cursor = cursor.clamp(text);
    let line = chars_of(text, cursor.line);
    let n = line.len();
    let mut i = cursor.col.min(n);
    if i < n && word_class(line[i]) != 0 {
        while i + 1 < n && word_class(line[i + 1]) != 0 {
            i += 1;
        }
        return Cursor::new(cursor.line, i);
    }
    while i < n && word_class(line[i]) == 0 {
        i += 1;
    }
    if i >= n {
        return next_line_start(text, cursor);
    }
    while i + 1 < n && word_class(line[i + 1]) != 0 {
        i += 1;
    }
    Cursor::new(cursor.line, i)
}

/// `gg`: the first line.
pub fn document_start() -> Cursor {
    Cursor::new(0, 0)
}

/// `G`: the last line.
pub fn document_end(text: &str) -> Cursor {
    Cursor::new(line_count(text).saturating_sub(1), 0)
}

// -- ranges and operators ---------------------------------------------------

/// An ordered span of source between two cursors, as byte offsets. Operators
/// act on a range rather than a motion so the direction of the motion never
/// matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub from: usize,
    pub to: usize,
}

impl Range {
    /// The empty range at one cursor.
    pub fn empty(text: &str, cursor: Cursor) -> Range {
        let at = cursor.clamp(text).byte_offset(text);
        Range { from: at, to: at }
    }

    /// A range spanning `start` to `end`, ordered. `inclusive` takes the
    /// character the motion landed on, which is how an operator treats an `e`
    /// motion and how `x` takes the character under the cursor.
    pub fn between(text: &str, start: Cursor, end: Cursor, inclusive: bool) -> Range {
        let start = start.clamp(text);
        let end = end.clamp(text);
        let mut from = start.byte_offset(text);
        let mut to = end.byte_offset(text);
        if inclusive && to < text.len() {
            to = end_of_char(text, to);
        }
        if to < from {
            std::mem::swap(&mut from, &mut to);
        }
        Range { from, to }
    }

    pub fn is_empty(&self) -> bool {
        self.from == self.to
    }
}

/// The byte offset just past the character ending at `end`.
fn end_of_char(text: &str, end: usize) -> usize {
    text[end..]
        .chars()
        .next()
        .map_or(end, |ch| end + ch.len_utf8())
}

/// Delete `range` and leave the cursor at its start.
pub fn delete_range(text: &str, range: Range) -> (String, Cursor) {
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..range.from]);
    out.push_str(&text[range.to..]);
    let cursor = Cursor::from_byte(&out, range.from);
    (out, cursor)
}

/// `x`: delete the character under the cursor.
pub fn delete_char_at(text: &str, cursor: Cursor) -> (String, Cursor) {
    let cursor = cursor.clamp(text);
    delete_range(text, Range::between(text, cursor, cursor, true))
}

/// `dd`: delete `count` lines starting at the cursor's line.
///
/// The range runs from the start of the first deleted line to the start of the
/// line after the last one, so each deleted line takes its trailing newline
/// with it and the surviving lines stay joined. Deleting through the end of the
/// file therefore leaves whatever trailing newline was already there.
pub fn delete_lines(text: &str, cursor: Cursor, count: usize) -> (String, Cursor) {
    let cursor = cursor.clamp(text);
    let count = count.max(1);
    let last = line_count(text).saturating_sub(1);
    let first = cursor.line.min(last);
    let from = offset_of_line(text, first);
    let to = offset_of_line(text, (first + count).min(line_count(text)));
    let (out, _) = delete_range(text, Range { from, to });
    let line = first.min(line_count(&out).saturating_sub(1));
    (out, Cursor::new(line, 0))
}

/// Byte offset at which 0-based line `line` starts.
fn offset_of_line(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    let mut offset = 0usize;
    for (index, current) in text.split('\n').enumerate() {
        if index == line {
            return offset;
        }
        offset += current.len() + 1;
    }
    text.len()
}

// -- undo history -----------------------------------------------------------

/// One reversible step in a buffer's history: the text as it was, and the
/// cursor that was there with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoStep {
    /// The text before the edit.
    pub before: String,
    /// Where the cursor was before the edit.
    pub cursor_before: Cursor,
}

/// A buffer's linear undo history.
///
/// Steps are whole-text snapshots rather than deltas. A markdown buffer is
/// small enough that a snapshot per keystroke is cheap next to the re-derive
/// every edit already triggers, and snapshots make an edit atomic: undo
/// restores text and caret together, with no second operation for the two to
/// disagree about.
///
/// The stack holds one entry per applied edit, `steps[i].before` being the text
/// that existed before edit `i`. `undone` counts how many entries at the end
/// have been walked back, so the text the buffer holds at any point in the walk
/// is `steps[len - undone].before`. Undoing does not pop: the entry has to
/// still be there for redo. `latest` holds the text and caret after the most
/// recent edit, which is what redo restores once everything has been walked
/// back - the one state the indexing above cannot name.
#[derive(Debug, Clone, Default)]
pub struct History {
    steps: Vec<UndoStep>,
    undone: usize,
    latest: Option<(String, Cursor)>,
    limit: usize,
}

/// How many steps a buffer keeps before the oldest fall off the front.
const DEFAULT_LIMIT: usize = 500;

impl History {
    pub fn new() -> Self {
        Self {
            steps: Vec::new(),
            undone: 0,
            latest: None,
            limit: DEFAULT_LIMIT,
        }
    }

    /// A history that keeps only `limit` steps. The tests use this to exercise
    /// the bound without recording five hundred edits.
    pub fn with_limit(limit: usize) -> Self {
        Self {
            limit: limit.max(1),
            ..Self::new()
        }
    }

    /// Record an applied edit.
    pub fn push(
        &mut self,
        before: String,
        cursor_before: Cursor,
        after: String,
        cursor_after: Cursor,
    ) {
        // A fresh edit invalidates anything that had been undone: there is no
        // longer a future to redo into.
        let keep = self.steps.len() - self.undone;
        self.steps.truncate(keep);
        self.undone = 0;
        self.steps.push(UndoStep {
            before,
            cursor_before,
        });
        self.latest = Some((after, cursor_after));
        if self.steps.len() > self.limit {
            let excess = self.steps.len() - self.limit;
            self.steps.drain(..excess);
        }
    }

    /// Whether [`History::undo`] would have anything to do.
    pub fn can_undo(&self) -> bool {
        self.undone < self.steps.len()
    }

    /// Whether [`History::redo`] would have anything to do.
    pub fn can_redo(&self) -> bool {
        self.undone > 0
    }

    /// How many steps are recorded, applied or walked back.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Walk back one edit, returning the text and cursor to restore.
    pub fn undo(&mut self) -> Option<(String, Cursor)> {
        if !self.can_undo() {
            return None;
        }
        self.undone += 1;
        let step = self.steps.get(self.steps.len() - self.undone)?;
        Some((step.before.clone(), step.cursor_before))
    }

    /// Walk forward one undone edit, returning the text and cursor to restore.
    pub fn redo(&mut self) -> Option<(String, Cursor)> {
        if !self.can_redo() {
            return None;
        }
        self.undone -= 1;
        if self.undone == 0 {
            // Everything is applied again: the state the history was in
            // before the walk began.
            return self.latest.clone();
        }
        let step = self.steps.get(self.steps.len() - self.undone)?;
        Some((step.before.clone(), step.cursor_before))
    }
}

// -- task lists -------------------------------------------------------------

/// Where a task-list item's checkbox sits in its source line: the byte offset
/// of the `[` and the width of the whole `[ ]` / `[x]` token.
///
/// A line has to look like a list item before it counts: optional indent, then
/// `-`, `*`, `+` or `N.`/`N)`, then a space, then the checkbox. Requiring that
/// keeps a `[ ]` inside ordinary prose - a link label, a code sample - from
/// being something Space will silently rewrite.
fn task_marker(source: &str) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() && (bytes[index] == b' ' || bytes[index] == b'\t') {
        index += 1;
    }
    // Blockquote markers, so a task inside a quote is still a task.
    while bytes.get(index) == Some(&b'>') {
        index += 1;
        if bytes.get(index) == Some(&b' ') {
            index += 1;
        }
    }
    if matches!(bytes.get(index), Some(b'-') | Some(b'*') | Some(b'+')) {
        index += 1;
    } else {
        let digits = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == digits || !matches!(bytes.get(index), Some(b'.') | Some(b')')) {
            return None;
        }
        index += 1;
    }
    if bytes.get(index) == Some(&b' ') {
        index += 1;
    }
    if bytes.get(index) != Some(&b'[') {
        return None;
    }
    if !matches!(bytes.get(index + 1), Some(b' ') | Some(b'x') | Some(b'X')) {
        return None;
    }
    if bytes.get(index + 2) != Some(&b']') {
        return None;
    }
    Some((index, 3))
}

/// Flip the checkbox on one source line, returning the new text and a cursor
/// resting on the item.
///
/// `None` when the line is not a task item, which is what keeps the caller
/// from reporting a toggle that did not happen.
pub fn toggle_task_line(text: &str, line: usize) -> Option<(String, Cursor)> {
    let source = line_at(text, line);
    let (offset, _) = task_marker(source)?;
    // The character inside the brackets is the state.
    let flipped = if &source[offset + 1..offset + 2] == " " {
        "x"
    } else {
        " "
    };
    let mut replacement = String::with_capacity(source.len());
    replacement.push_str(&source[..offset + 1]);
    replacement.push_str(flipped);
    replacement.push_str(&source[offset + 2..]);

    let from = Cursor::new(line, 0).byte_offset(text);
    let to = from + source.len();
    let mut out = String::with_capacity(text.len() + 1);
    out.push_str(&text[..from]);
    out.push_str(&replacement);
    out.push_str(&text[to..]);
    let cursor = Cursor::new(line, source[..offset].chars().count());
    Some((out, cursor))
}

/// Whether a source line is a task-list item with a checkbox.
pub fn is_task_line(text: &str, line: usize) -> bool {
    task_marker(line_at(text, line)).is_some()
}

// -- the editor's view of the source ----------------------------------------

/// How many columns one grapheme cluster occupies in the editor.
///
/// A tab is worth `tab_width` columns rather than the one it counts as in the
/// buffer. This is display only: the text keeps its tabs, and every cursor
/// position stays a character offset, so nothing downstream has to know.
fn cluster_width(cluster: &str, tab_width: usize) -> usize {
    if cluster == "\t" {
        tab_width.max(1)
    } else {
        UnicodeWidthStr::width(cluster)
    }
}

/// The grapheme clusters of a line: each one's first character offset, its
/// character count, and its width in columns. The cursor is a character
/// offset and a cell is a column, and a cluster is where the two meet: a
/// family emoji is five characters, one cluster, two columns.
fn clusters(line: &str, tab_width: usize) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
    let mut at = 0usize;
    line.graphemes(true).map(move |cluster| {
        let start = at;
        let count = cluster.chars().count();
        at += count;
        (start, count, cluster_width(cluster, tab_width))
    })
}

/// The character offset a display column lands on: the inverse of
/// [`display_column`], for a mouse, which arrives in columns.
///
/// A column inside a wide character or a tab belongs to the character that
/// covers it, so clicking either half of a wide character puts the cursor on
/// it. A column past the end of the line gives the offset one past its last
/// character, which is where insert mode wants it and where
/// `clamp_cursor` will pull it back from in normal mode.
pub fn char_at_column(line: &str, column: usize, tab_width: usize) -> usize {
    let mut at = 0usize;
    for (start, _, width) in clusters(line, tab_width) {
        if column < at + width {
            return start;
        }
        at += width;
    }
    line.chars().count()
}

/// The display column of a character offset within one line.
///
/// This is the inverse of nothing in particular: a cursor at character `col`
/// is drawn at this column, which is how the caret lands on the right cell
/// when the line in front of it contains tabs.
/// The screen columns a characterwise selection covers: the column its first
/// character starts at, and the column past its last one.
///
/// The two cursors arrive in whatever order they were made in, and in
/// character offsets. Neither is a column once a line holds a tab or a wide
/// character, and vim's selection includes the character under its far end,
/// which may be two columns of it. Doing that arithmetic in one place is the
/// point: the editor paints the selection and the golden screens paint it
/// again, and the two have to agree.
pub fn selection_columns(
    text: &str,
    start: Cursor,
    end: Cursor,
    tab_width: usize,
) -> ((usize, usize), (usize, usize)) {
    let (first, far) = if (start.line, start.col) <= (end.line, end.col) {
        (start, end)
    } else {
        (end, start)
    };
    let from = display_column(line_at(text, first.line), first.col, tab_width);
    let to = display_column(line_at(text, far.line), far.col + 1, tab_width);
    ((first.line, from), (far.line, to))
}

/// The display column of character offset `col`. An offset inside a
/// cluster counts the whole cluster: a caret cannot sit between the parts
/// of one, so it sits after.
pub fn display_column(line: &str, col: usize, tab_width: usize) -> usize {
    clusters(line, tab_width)
        .take_while(|&(start, _, _)| start < col)
        .map(|(_, _, width)| width)
        .sum()
}

/// Build a display document from the raw source, one row per line, for the
/// editor to paint.
///
/// The rows are marked `fixed` on purpose: `Layout`'s soft wrapper rebuilds a
/// line from whitespace-delimited words joined by single spaces, which would
/// silently rewrite the author's spacing on screen. An editor has to show the
/// source verbatim, so long lines pan horizontally (`h`/`l`) instead of
/// wrapping. Every row therefore maps to exactly one source line and one row,
/// which also makes the cursor's column land on the cell it names.
///
/// Tabs are expanded to spaces here rather than left as literal characters:
/// a terminal cell is one column wide, so a literal tab would draw as a
/// single column and quietly disagree with both the cursor and the configured
/// tab width. The buffer keeps its tabs either way.
pub fn source_doc(text: &str, tab_width: usize) -> RenderedDoc {
    let lines: Vec<&str> = text.split('\n').collect();
    let rows = lines
        .iter()
        .enumerate()
        .map(|(index, line)| Row {
            spans: if line.is_empty() {
                Vec::new()
            } else {
                vec![Span::new(Role::Plain, expand_tabs(line, tab_width))]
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
        // The source view indexes nothing: a footnote jump there would be a
        // jump between two lines of raw markdown, which `/` already does.
        footnotes: Vec::new(),
        images: Vec::new(),
    }
}

/// Replace tabs with `tab_width` spaces each, leaving everything else alone.
///
/// Flat, not to a tab stop: a tab is `tab_width` columns wherever it sits.
/// That is the rule the caret's arithmetic uses, so the reader's layout uses
/// it too, and a tab is the same width on both sides of `i`.
pub(crate) fn expand_tabs(line: &str, tab_width: usize) -> String {
    if !line.contains('\t') {
        return line.to_string();
    }
    let width = tab_width.max(1);
    let mut out = String::with_capacity(line.len() + width);
    for ch in line.chars() {
        if ch == '\t' {
            for _ in 0..width {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        Cursor, History, Range, backspace, char_at_column, delete_char_at, delete_forward,
        delete_lines, delete_range, display_column, document_end, document_start, insert_text,
        is_task_line, line_at, line_count, move_left, move_line_end, move_line_start, move_right,
        move_vertical, selection_columns, source_doc, toggle_task_line, word_bounds, word_last,
        word_prev, word_start,
    };
    use crate::core::model::Role;

    #[test]
    fn word_bounds_is_the_run_of_one_class_around_the_cursor() {
        let text = "foo.bar  baz\n";
        let at = |col| word_bounds(text, Cursor::new(0, col));
        assert_eq!(at(1), (Cursor::new(0, 0), Cursor::new(0, 3)));
        assert_eq!(at(0), (Cursor::new(0, 0), Cursor::new(0, 3)));
        assert_eq!(at(3), (Cursor::new(0, 3), Cursor::new(0, 4)));
        assert_eq!(at(5), (Cursor::new(0, 4), Cursor::new(0, 7)));
        // Whitespace is a run too, so a double-click between words takes
        // the gap rather than nothing.
        assert_eq!(at(8), (Cursor::new(0, 7), Cursor::new(0, 9)));
        // Past the end of the line there is nothing to take.
        assert_eq!(at(12), (Cursor::new(0, 12), Cursor::new(0, 12)));
        assert_eq!(at(40), (Cursor::new(0, 12), Cursor::new(0, 12)));
    }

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
        let doc = source_doc(text, 4);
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
        let doc = source_doc("a    b\n", 4);
        let joined: String = doc.rows[0].spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "a    b");
    }

    #[test]
    fn source_doc_shows_the_source_verbatim_apart_from_tab_width() {
        let text = "  leading\n\tcode\n\nplain";
        let doc = source_doc(text, 4);
        // Every non-tab character sits at the same offset it has in the
        // source, which is what keeps the cursor on the right character.
        assert_eq!(doc.rows[0].spans[0].text, "  leading");
        assert_eq!(doc.rows[3].spans[0].text, "plain");
        // The tab is the one thing that differs: drawn across four columns
        // rather than the one cell it would otherwise occupy.
        assert_eq!(doc.rows[1].spans[0].text, "    code");
        assert_eq!(line_count(text), doc.rows.len());
        assert_eq!(line_at(text, 1), "\tcode");
    }

    #[test]
    fn a_tab_only_line_becomes_blanks() {
        let doc = source_doc("\t\n\t\t\n", 4);
        assert_eq!(doc.rows[0].spans[0].text, "    ");
        assert_eq!(doc.rows[1].spans[0].text, "        ");
        // Still not blank rows: they hold whitespace the cursor can sit in.
        assert!(!doc.rows[0].blank);
    }

    #[test]
    fn tab_width_one_leaves_a_tab_as_one_column() {
        let doc = source_doc("\ta", 1);
        assert_eq!(doc.rows[0].spans[0].text, " a");
    }

    #[test]
    fn display_column_counts_tabs_at_their_width() {
        assert_eq!(display_column("abc", 3, 4), 3);
        // A tab before the cursor is worth its width, not one.
        assert_eq!(display_column("\tabc", 0, 4), 0);
        assert_eq!(display_column("\tabc", 1, 4), 4);
        assert_eq!(display_column("\tabc", 2, 4), 5);
        assert_eq!(display_column("\t\tx", 2, 4), 8);
        // Past the end of the line clamps to its display width.
        assert_eq!(display_column("\tx", 99, 4), 5);
    }

    #[test]
    fn a_column_lands_on_the_character_that_covers_it() {
        // The inverse of `display_column`, and a round trip for every
        // character offset in a line that holds both a tab and a wide one.
        let line = "a\tbc\u{4f60}d";
        for col in 0..line.chars().count() {
            let column = display_column(line, col, 4);
            assert_eq!(char_at_column(line, column, 4), col, "offset {col}");
        }
        // Either half of a wide character is that character.
        let wide_at = display_column(line, 4, 4);
        assert_eq!(char_at_column(line, wide_at, 4), 4);
        assert_eq!(char_at_column(line, wide_at + 1, 4), 4);
        // And any column inside a tab is the tab.
        assert_eq!(char_at_column(line, 1, 4), 1);
        assert_eq!(char_at_column(line, 4, 4), 1);
        // Past the end is one past the last character.
        assert_eq!(char_at_column(line, 999, 4), line.chars().count());
    }

    #[test]
    fn a_selection_is_measured_in_columns_and_past_its_last_character() {
        let text = "ab\tcd\n你好世界\n";
        // Plain: from the first character to past the last one.
        assert_eq!(
            selection_columns(text, Cursor::new(0, 0), Cursor::new(0, 1), 4),
            ((0, 0), (0, 2))
        );
        // A tab before the far end is worth its width.
        assert_eq!(
            selection_columns(text, Cursor::new(0, 0), Cursor::new(0, 3), 4),
            ((0, 0), (0, 7))
        );
        // A wide character at the far end is covered whole, not half.
        assert_eq!(
            selection_columns(text, Cursor::new(1, 0), Cursor::new(1, 1), 4),
            ((1, 0), (1, 4))
        );
        // And one before the near end pushes it along.
        assert_eq!(
            selection_columns(text, Cursor::new(1, 2), Cursor::new(1, 2), 4),
            ((1, 4), (1, 6))
        );
    }

    #[test]
    fn a_backwards_selection_is_the_same_selection() {
        // The anchor and the cursor arrive in whatever order they were made.
        let text = "hello\n";
        assert_eq!(
            selection_columns(text, Cursor::new(0, 3), Cursor::new(0, 1), 4),
            selection_columns(text, Cursor::new(0, 1), Cursor::new(0, 3), 4)
        );
    }

    #[test]
    fn display_column_accounts_for_wide_characters() {
        // The editor draws what the terminal shows, so a wide character is
        // two columns wide in the caret's arithmetic too.
        assert_eq!(display_column("é", 1, 4), 1);
        assert_eq!(display_column("你好", 1, 4), 2);
        assert_eq!(display_column("a你b", 2, 4), 3);
    }

    // -- word motions --------------------------------------------------------

    #[test]
    fn word_start_skips_the_current_word_and_the_space_after_it() {
        let text = "foo bar baz";
        assert_eq!(word_start(text, Cursor::new(0, 0)), Cursor::new(0, 4));
        assert_eq!(word_start(text, Cursor::new(0, 4)), Cursor::new(0, 8));
        // Already on a word start: still moves to the next one.
        assert_eq!(word_start(text, Cursor::new(0, 1)), Cursor::new(0, 4));
    }

    #[test]
    fn word_start_treats_punctuation_as_its_own_word() {
        let text = "foo.bar";
        assert_eq!(word_start(text, Cursor::new(0, 0)), Cursor::new(0, 3));
        assert_eq!(word_start(text, Cursor::new(0, 3)), Cursor::new(0, 4));
    }

    #[test]
    fn word_start_crosses_to_the_next_line_past_the_last_word() {
        let text = "one two\nthree";
        assert_eq!(word_start(text, Cursor::new(0, 4)), Cursor::new(1, 0));
    }

    #[test]
    fn word_prev_lands_on_the_previous_word_start() {
        let text = "foo bar baz";
        assert_eq!(word_prev(text, Cursor::new(0, 8)), Cursor::new(0, 4));
        assert_eq!(word_prev(text, Cursor::new(0, 4)), Cursor::new(0, 0));
        // From the middle of a word, back to its start.
        assert_eq!(word_prev(text, Cursor::new(0, 2)), Cursor::new(0, 0));
    }

    #[test]
    fn word_last_lands_on_the_final_character() {
        let text = "foo bar";
        assert_eq!(word_last(text, Cursor::new(0, 0)), Cursor::new(0, 2));
        assert_eq!(word_last(text, Cursor::new(0, 2)), Cursor::new(0, 2));
        // From whitespace it finds the next word's end.
        assert_eq!(word_last(text, Cursor::new(0, 3)), Cursor::new(0, 6));
    }

    #[test]
    fn document_motions_reach_both_ends() {
        let text = "a\nb\nc";
        assert_eq!(document_start(), Cursor::new(0, 0));
        assert_eq!(document_end(text), Cursor::new(2, 0));
    }

    // -- operators -----------------------------------------------------------

    #[test]
    fn a_range_spans_two_cursors_in_either_direction() {
        let text = "abcdef";
        let forward = Range::between(text, Cursor::new(0, 1), Cursor::new(0, 4), false);
        assert_eq!(&text[forward.from..forward.to], "bcd");
        let backward = Range::between(text, Cursor::new(0, 4), Cursor::new(0, 1), false);
        assert_eq!(&text[backward.from..backward.to], "bcd");
    }

    #[test]
    fn an_inclusive_range_takes_the_character_it_lands_on() {
        // How `de` behaves: the `e` motion lands on the last char and the
        // operator takes it too.
        let text = "foo bar";
        let range = Range::between(
            text,
            Cursor::new(0, 0),
            word_last(text, Cursor::new(0, 0)),
            true,
        );
        let (out, cursor) = delete_range(text, range);
        assert_eq!(out, " bar");
        assert_eq!(cursor, Cursor::new(0, 0));
    }

    #[test]
    fn a_non_inclusive_range_stops_before_its_end() {
        // How `dw` behaves: `w` lands on the next word's first character and
        // the operator stops there, taking the trailing space with the word.
        let text = "foo bar";
        let range = Range::between(
            text,
            Cursor::new(0, 0),
            word_start(text, Cursor::new(0, 0)),
            false,
        );
        let (out, _) = delete_range(text, range);
        assert_eq!(out, "bar");
    }

    #[test]
    fn change_word_keeps_the_following_space() {
        // `cw` is `ce` in vim: it takes the word but not the space after it.
        let text = "foo bar";
        let target = word_last(text, Cursor::new(0, 0));
        let range = Range::between(text, Cursor::new(0, 0), target, true);
        let (out, _) = delete_range(text, range);
        assert_eq!(out, " bar");
    }

    #[test]
    fn delete_char_at_removes_one_character() {
        let (out, cursor) = delete_char_at("abc", Cursor::new(0, 1));
        assert_eq!(out, "ac");
        assert_eq!(cursor, Cursor::new(0, 1));
        // At the end of a line it pulls in the newline, as vim's `x` does.
        let (out, _) = delete_char_at("ab\ncd", Cursor::new(0, 2));
        assert_eq!(out, "abcd");
    }

    #[test]
    fn delete_lines_removes_whole_lines() {
        let (out, cursor) = delete_lines("one\ntwo\nthree\n", Cursor::new(0, 1), 1);
        assert_eq!(out, "two\nthree\n");
        assert_eq!(cursor, Cursor::new(0, 0));
    }

    #[test]
    fn delete_lines_honours_a_count() {
        let (out, _) = delete_lines("a\nb\nc\nd", Cursor::new(1, 0), 2);
        assert_eq!(out, "a\nd");
    }

    #[test]
    fn deleting_the_last_line_keeps_a_line_under_the_cursor() {
        // The trailing newline that was already there stays, so the buffer is
        // "one\n": two lines, the second empty. The cursor lands on it.
        let (out, cursor) = delete_lines("one\ntwo", Cursor::new(1, 2), 1);
        assert_eq!(out, "one\n");
        assert_eq!(cursor, Cursor::new(1, 0));
    }

    #[test]
    fn deleting_every_line_leaves_an_empty_buffer() {
        let (out, cursor) = delete_lines("only\n", Cursor::new(0, 0), 1);
        assert_eq!(out, "");
        assert_eq!(cursor, Cursor::new(0, 0));
    }

    // -- undo history --------------------------------------------------------

    /// Record an edit from `before` to `after` with the caret it leaves.
    fn step(history: &mut History, before: &str, after: &str, at: usize) {
        history.push(
            before.to_string(),
            Cursor::new(0, before.len()),
            after.to_string(),
            Cursor::new(0, at),
        );
    }

    #[test]
    fn a_fresh_history_can_do_nothing() {
        let mut history = History::new();
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.undo(), None);
        assert_eq!(history.redo(), None);
    }

    #[test]
    fn undo_walks_back_through_edits_and_redo_walks_forward() {
        let mut history = History::new();
        step(&mut history, "", "a", 1);
        step(&mut history, "a", "ab", 2);
        assert!(history.can_undo());
        assert_eq!(history.undo(), Some(("a".to_string(), Cursor::new(0, 1))));
        assert_eq!(history.undo(), Some((String::new(), Cursor::new(0, 0))));
        assert!(!history.can_undo());
        // Walked all the way back, so there is a way forward.
        assert!(history.can_redo());
        assert_eq!(history.redo(), Some(("a".to_string(), Cursor::new(0, 1))));
        assert_eq!(history.redo(), Some(("ab".to_string(), Cursor::new(0, 2))));
        assert!(!history.can_redo());
    }

    #[test]
    fn a_new_edit_discards_the_undone_future() {
        let mut history = History::new();
        step(&mut history, "", "a", 1);
        step(&mut history, "a", "ab", 2);
        assert!(history.undo().is_some());
        assert!(history.can_redo());
        // Typing again after an undo means the undone step never comes back.
        step(&mut history, "a", "aX", 2);
        assert!(!history.can_redo());
        assert_eq!(history.undo(), Some(("a".to_string(), Cursor::new(0, 1))));
    }

    #[test]
    fn the_history_is_bounded_and_drops_the_oldest_steps() {
        let mut history = History::with_limit(3);
        for step_index in 0..5 {
            let before = "x".repeat(step_index);
            history.push(
                before.clone(),
                Cursor::new(0, 0),
                "x".repeat(step_index + 1),
                Cursor::new(0, step_index),
            );
        }
        assert_eq!(history.len(), 3);
        // Only the last three steps survive, so undoing three times bottoms out
        // on the text as it stood when the fourth edit was recorded.
        assert_eq!(history.undo().unwrap().0, "xxxx");
        assert_eq!(history.undo().unwrap().0, "xxx");
        assert_eq!(history.undo().unwrap().0, "xx");
        assert!(!history.can_undo());
    }

    #[test]
    fn undo_and_redo_agree_with_a_long_interleaving() {
        let mut history = History::new();
        // Edit, undo, edit, undo, redo, undo - the awkward orderings.
        step(&mut history, "", "1", 1);
        assert_eq!(history.undo().unwrap().0, "");
        step(&mut history, "", "ab", 2);
        assert_eq!(history.undo().unwrap().0, "");
        assert_eq!(history.redo().unwrap().0, "ab");
        assert_eq!(history.undo().unwrap().0, "");
        assert!(!history.can_undo());
    }

    // -- task lists -----------------------------------------------------------

    #[test]
    fn toggling_flips_the_space_in_a_bracket_to_an_x() {
        let (out, _) = toggle_task_line("- [ ] write it down", 0).expect("a task line");
        assert_eq!(out, "- [x] write it down");
        let (out, _) = toggle_task_line("- [x] write it down", 0).expect("a task line");
        assert_eq!(out, "- [ ] write it down");
    }

    #[test]
    fn toggling_round_trips() {
        let text = "- [ ] one\n- [x] two\n";
        let (once, _) = toggle_task_line(text, 0).expect("task");
        let (twice, _) = toggle_task_line(&once, 0).expect("task");
        assert_eq!(twice, text);
    }

    #[test]
    fn toggling_leaves_the_rest_of_the_line_alone() {
        let (out, _) = toggle_task_line("  - [ ] indented [not a box] tail", 0).expect("task");
        assert_eq!(out, "  - [x] indented [not a box] tail");
    }

    #[test]
    fn toggling_accepts_the_list_marker_spellings() {
        for source in [
            "- [ ] dash",
            "* [ ] star",
            "+ [ ] plus",
            "1. [ ] one",
            "10) [ ] ten",
            "\t- [ ] tabbed",
            "> - [ ] quoted",
            "> > - [ ] doubly quoted",
        ] {
            let (out, _) = toggle_task_line(source, 0)
                .unwrap_or_else(|| panic!("{source:?} should be a task line"));
            assert!(out.contains("[x]"), "{source:?} did not toggle");
        }
    }

    #[test]
    fn a_bracket_pair_that_is_not_a_task_is_left_alone() {
        for source in [
            "A paragraph with [brackets] in it.",
            "- a plain list item",
            "[ ] not a list item",
            "- [nope] not a checkbox",
            "- [abc] three letters",
            "- [  ] two spaces",
        ] {
            assert_eq!(
                toggle_task_line(source, 0),
                None,
                "{source:?} should not be treated as a task"
            );
        }
    }

    #[test]
    fn a_task_inside_a_quote_still_toggles() {
        let (out, _) = toggle_task_line("> - [ ] inside a quote", 0).expect("quoted task");
        assert_eq!(out, "> - [x] inside a quote");
    }

    #[test]
    fn toggling_only_touches_the_named_line() {
        let text = "intro\n- [ ] first\n- [x] second\noutro\n";
        let (out, cursor) = toggle_task_line(text, 2).expect("task on line 2");
        assert_eq!(out, "intro\n- [ ] first\n- [ ] second\noutro\n");
        assert_eq!(cursor.line, 2);
    }

    #[test]
    fn toggling_past_the_end_of_the_buffer_is_not_a_task() {
        assert_eq!(toggle_task_line("one\n", 9), None);
    }

    #[test]
    fn is_task_line_agrees_with_toggling() {
        assert!(is_task_line("- [ ] yes", 0));
        assert!(!is_task_line("- plain", 0));
        assert!(!is_task_line("prose", 0));
    }
}

#[cfg(test)]
mod cluster_tests {
    use super::{Cursor, char_at_column, display_column, move_left, move_right};

    const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";

    #[test]
    fn a_family_is_five_characters_one_cluster_and_two_columns() {
        let line = format!("a {FAMILY} b");
        assert_eq!(FAMILY.chars().count(), 5);
        assert_eq!(display_column(&line, 2, 4), 2);
        // Any offset inside the cluster sits after it.
        assert_eq!(display_column(&line, 3, 4), 4);
        assert_eq!(display_column(&line, 7, 4), 4);
        assert_eq!(display_column(&line, 8, 4), 5);
        assert_eq!(display_column(&line, 9, 4), 6);
        // A column on either half of the glyph is the cluster's start.
        assert_eq!(char_at_column(&line, 2, 4), 2);
        assert_eq!(char_at_column(&line, 3, 4), 2);
        assert_eq!(char_at_column(&line, 4, 4), 7);
        assert_eq!(char_at_column(&line, 5, 4), 8);
    }

    #[test]
    fn the_cursor_steps_over_a_cluster_not_into_it() {
        let text = format!("a{FAMILY}b\n");
        let at = move_right(&text, Cursor::new(0, 0));
        assert_eq!(at, Cursor::new(0, 1));
        let at = move_right(&text, at);
        assert_eq!(at, Cursor::new(0, 6), "past the whole family");
        let at = move_right(&text, at);
        assert_eq!(at, Cursor::new(0, 7));
        assert_eq!(move_left(&text, Cursor::new(0, 7)), Cursor::new(0, 6));
        assert_eq!(move_left(&text, Cursor::new(0, 6)), Cursor::new(0, 1));
        // From inside the cluster, left goes to its start.
        assert_eq!(move_left(&text, Cursor::new(0, 3)), Cursor::new(0, 1));
        assert_eq!(move_left(&text, Cursor::new(0, 1)), Cursor::new(0, 0));
        // Combining marks ride with their base: é as e + U+0301.
        let text = "e\u{301}x\n";
        assert_eq!(move_right(text, Cursor::new(0, 0)), Cursor::new(0, 2));
        assert_eq!(display_column(text, 2, 4), 1);
    }
}

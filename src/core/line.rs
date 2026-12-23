//! One line of editable text with a cursor in it, for a field in a box.
//!
//! The cursor is a byte offset on a grapheme boundary, so a family emoji is
//! one step and one `Backspace`, as it is in the editor.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    text: String,
    cursor: usize,
}

impl Line {
    /// A line holding `text`, the cursor at its end.
    pub fn new(text: String) -> Self {
        let cursor = text.len();
        Self { text, cursor }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn insert(&mut self, ch: char) {
        self.text.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
    }

    fn before(&self) -> usize {
        self.text[..self.cursor]
            .graphemes(true)
            .next_back()
            .map_or(0, str::len)
    }

    fn after(&self) -> usize {
        self.text[self.cursor..]
            .graphemes(true)
            .next()
            .map_or(0, str::len)
    }

    pub fn left(&mut self) {
        self.cursor -= self.before();
    }

    pub fn right(&mut self) {
        self.cursor += self.after();
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.text.len();
    }

    pub fn backspace(&mut self) {
        let from = self.cursor - self.before();
        self.text.replace_range(from..self.cursor, "");
        self.cursor = from;
    }

    pub fn delete(&mut self) {
        let to = self.cursor + self.after();
        self.text.replace_range(self.cursor..to, "");
    }

    /// What `width` columns show of the line, and the cursor's column in
    /// them: the line scrolls left only as far as the cursor needs, which
    /// takes a column of its own at the end of the text.
    pub fn window(&self, width: usize) -> (String, usize) {
        let mut start = 0;
        let column = |start: usize| UnicodeWidthStr::width(&self.text[start..self.cursor]);
        while start < self.cursor && column(start) + 1 > width {
            start += self.text[start..]
                .graphemes(true)
                .next()
                .map_or(1, str::len);
        }
        let mut shown = String::new();
        for cluster in self.text[start..].graphemes(true) {
            if UnicodeWidthStr::width(shown.as_str()) + UnicodeWidthStr::width(cluster) > width {
                break;
            }
            shown.push_str(cluster);
        }
        (shown, column(start))
    }
}

#[cfg(test)]
mod tests {
    use super::Line;

    #[test]
    fn typing_moving_and_deleting_are_by_whole_characters() {
        let mut line = Line::new("a👨‍👩‍👧é".to_string());
        line.left();
        line.backspace();
        assert_eq!(line.text(), "aé");
        line.insert('日');
        line.home();
        line.left();
        line.delete();
        assert_eq!(line.text(), "日é");
        line.end();
        line.right();
        line.delete();
        line.insert('z');
        assert_eq!(line.text(), "日éz");
    }

    #[test]
    fn the_window_keeps_the_cursor_in_sight() {
        let mut line = Line::new("/home/me/notes.md".to_string());
        assert_eq!(line.window(40), ("/home/me/notes.md".to_string(), 17));
        assert_eq!(line.window(9), ("notes.md".to_string(), 8));
        line.home();
        assert_eq!(line.window(9), ("/home/me/".to_string(), 0));
        // A wide character is never cut in half.
        assert_eq!(Line::new("日本".to_string()).window(4), ("本".into(), 2));
    }
}

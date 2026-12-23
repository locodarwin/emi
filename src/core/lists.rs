//! What `Enter` does in a list: the next item, or the end of the list.

use crate::core::edit::{self, Cursor};

/// A line that is a list item, in parts, each as it was typed.
struct Item<'a> {
    /// The marks of the quotes it is in, `> `.
    quote: &'a str,
    indent: &'a str,
    marker: Marker<'a>,
    /// The spaces between the marker and the text.
    gap: &'a str,
    task: bool,
    text: &'a str,
}

enum Marker<'a> {
    Bullet(&'a str),
    /// A number and the `.` or `)` after it.
    Number(u64, &'a str),
}

impl Item<'_> {
    /// The columns its marker is in from the edge of what holds it. A tab
    /// goes to the next fourth column, as markdown has it.
    fn depth(&self) -> usize {
        self.indent.chars().fold(0, |at, c| match c {
            '\t' => at / 4 * 4 + 4,
            _ => at + 1,
        })
    }

    /// The start of the item after this one.
    fn next(&self) -> String {
        let marker = match self.marker {
            Marker::Bullet(mark) => mark.to_string(),
            Marker::Number(n, end) => format!("{}{end}", n + 1),
        };
        // A lone space stands in for none, as an item with no text has.
        let gap = if self.gap.is_empty() { " " } else { self.gap };
        let task = if self.task { "[ ] " } else { "" };
        format!("{}{}{marker}{gap}{task}", self.quote, self.indent)
    }
}

/// Split `text` after its first characters that `keep` takes.
fn split_while(text: &str, keep: impl Fn(char) -> bool) -> (&str, &str) {
    text.split_at(text.find(|c| !keep(c)).unwrap_or(text.len()))
}

fn blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn parse(line: &str) -> Option<Item<'_>> {
    let line = line.trim_end_matches('\r');
    // Quote marks, each with its space.
    let mut quoted = 0;
    loop {
        let rest = &line[quoted..];
        let (indent, after) = split_while(rest, |c| c == ' ');
        if indent.len() > 3 || !after.starts_with('>') {
            break;
        }
        quoted += indent.len() + 1;
        quoted += usize::from(line[quoted..].starts_with(' '));
    }
    let (quote, rest) = line.split_at(quoted);
    let (indent, rest) = split_while(rest, blank);
    let (digits, after) = split_while(rest, |c| c.is_ascii_digit());
    let (marker, after) = if digits.is_empty() {
        let (mark, after) = rest.split_at_checked(1)?;
        if !matches!(mark, "-" | "*" | "+") {
            return None;
        }
        (Marker::Bullet(mark), after)
    } else {
        let (end, after) = after.split_at_checked(1)?;
        // Markdown stops at nine digits.
        if !matches!(end, "." | ")") || digits.len() > 9 {
            return None;
        }
        (Marker::Number(digits.parse().ok()?, end), after)
    };
    let (gap, text) = split_while(after, blank);
    if gap.is_empty() && !text.is_empty() {
        return None;
    }
    // `* * *` is a line across the page.
    let rule = |mark| {
        let marks = rest.chars().filter(|c| !blank(*c));
        marks.clone().all(|c| c == mark) && marks.count() > 2
    };
    if rule('-') || rule('*') {
        return None;
    }
    let after_box = ["[ ]", "[x]", "[X]"]
        .iter()
        .find_map(|mark| text.strip_prefix(mark))
        .filter(|after| after.is_empty() || after.starts_with(blank));
    Some(Item {
        quote,
        indent,
        marker,
        gap,
        task: after_box.is_some(),
        text: after_box.map_or(text, str::trim_start),
    })
}

/// Whether `line` is inside a fenced block, where a dash is a dash.
fn in_code(text: &str, line: usize) -> bool {
    let mut open: Option<(char, usize)> = None;
    for typed in text.split('\n').take(line) {
        let typed = typed.trim_start_matches(['>', ' ', '\t']);
        // A fence may open on an item's own line.
        let typed = parse(typed).map_or(typed, |item| item.text);
        let Some(mark) = typed.chars().next().filter(|c| matches!(c, '`' | '~')) else {
            continue;
        };
        let count = typed.chars().take_while(|c| *c == mark).count();
        match open {
            Some((fence, least)) => {
                let bare = typed[count..].trim().is_empty();
                if fence == mark && count >= least && bare {
                    open = None;
                }
            }
            // Three backticks with more after them are a word in code.
            None if mark == '`' && typed[count..].contains('`') => {}
            None if count >= 3 => open = Some((mark, count)),
            None => {}
        }
    }
    open.is_some()
}

/// `Enter` with the cursor in a list item: the text and the cursor after it,
/// or `None` where it is only a line break.
///
/// After some text the next item starts, with what followed the cursor in
/// it. On an item with none the list ends, or steps out to the one it is in.
pub fn enter(text: &str, cursor: Cursor) -> Option<(String, Cursor)> {
    let cursor = cursor.clamp(text);
    let line = edit::line_at(text, cursor.line);
    let item = parse(line)?;
    let at: usize = line.chars().take(cursor.col).map(char::len_utf8).sum();
    // In the marker, or before it, it is the line that is being broken.
    let start = line.trim_end_matches('\r').len() - item.text.len();
    let before_marker = at <= item.quote.len() + item.indent.len();
    if at < start && (!item.text.is_empty() || before_marker) || in_code(text, cursor.line) {
        return None;
    }
    let from = Cursor::new(cursor.line, 0).byte_offset(text);
    let end = if line.ends_with('\r') { "\r\n" } else { "\n" };
    let (from, to, put) = if !item.text.is_empty() {
        // A space at the break is neither line's.
        let rest = &text[from + at..];
        let skip = rest.len() - rest.trim_start_matches(blank).len();
        (from + at, from + at + skip, format!("{end}{}", item.next()))
    } else {
        let to = from + line.trim_end_matches('\r').len();
        let above = text[..from].split_terminator('\n').rev();
        let before = text[..from].split_terminator('\n').next_back();
        let outer = above
            .take_while(|line| {
                line.trim().is_empty() || line.starts_with(blank) || parse(line).is_some()
            })
            .filter_map(parse)
            .find(|above| above.quote == item.quote && above.depth() < item.depth());
        match outer {
            Some(outer) if item.depth() > 0 => (from, to, outer.next()),
            // The empty line is what ends a list: text right under an item
            // would be more of the item.
            _ => {
                let quote = item.quote;
                let apart = before.is_none_or(|line| {
                    let inside = line.strip_prefix(quote.trim_end()).unwrap_or(line);
                    inside.trim().is_empty()
                });
                let put = if apart {
                    quote.to_string()
                } else {
                    format!("{}{end}{quote}", quote.trim_end())
                };
                (from, to, put)
            }
        }
    };
    let out = format!("{}{put}{}", &text[..from], &text[to..]);
    let cursor = Cursor::from_byte(&out, from + put.len());
    Some((out, cursor))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Press `Enter` at the `|`, and show where it ends up.
    fn press(text: &str) -> String {
        let at = text.find('|').expect("a cursor");
        let text = text.replace('|', "");
        let cursor = Cursor::from_byte(&text, at);
        let (mut out, cursor) =
            enter(&text, cursor).unwrap_or_else(|| edit::insert_text(&text, cursor, "\n"));
        out.insert(cursor.byte_offset(&out), '|');
        out
    }

    #[test]
    fn enter_starts_the_next_item() {
        assert_eq!(press("- a|"), "- a\n- |");
        assert_eq!(press("* a|\n* b"), "* a\n* |\n* b");
        assert_eq!(press("  +  a|"), "  +  a\n  +  |");
        assert_eq!(press("1. a|"), "1. a\n2. |");
        assert_eq!(press("9) a|"), "9) a\n10) |");
        assert_eq!(press("- [x] a|"), "- [x] a\n- [ ] |");
        assert_eq!(press("3. [ ] a|"), "3. [ ] a\n4. [ ] |");
        assert_eq!(press("> - a|"), "> - a\n> - |");
        assert_eq!(press("- a|\r\nb"), "- a\r\n- |\r\nb");
    }

    #[test]
    fn enter_inside_an_item_takes_the_rest_along() {
        assert_eq!(press("- one| two"), "- one\n- |two");
        assert_eq!(press("- é |two"), "- é \n- |two");
        assert_eq!(press("- |two"), "- \n- |two");
        // Before the text it is only a line break.
        assert_eq!(press("|- two"), "\n|- two");
        assert_eq!(press("- [|x] two"), "- [\n|x] two");
        assert_eq!(press("a\n|- "), "a\n\n|- ");
    }

    #[test]
    fn enter_ends_a_quoted_list_under_any_line() {
        for above in [
            "\u{201c}Hi\u{201d}",
            "a\u{e9}",
            "\u{65e5}\u{672c}",
            ">\u{e9}",
            "x",
        ] {
            let out = press(&format!("{above}\n> - |"));
            assert_eq!(out, format!("{above}\n>\n> |"));
        }
        assert_eq!(press("> a\n>\n> - |"), "> a\n>\n> |");
    }

    #[test]
    fn code_in_a_line_is_not_a_fence() {
        assert_eq!(press("```x``` y\n- a|"), "```x``` y\n- a\n- |");
    }

    #[test]
    fn enter_on_an_empty_item_ends_the_list() {
        assert_eq!(press("- a\n- |"), "- a\n\n|");
        assert_eq!(press("1. a\n2. |\n\nb"), "1. a\n\n|\n\nb");
        assert_eq!(press("- [ ] a\n- [ ] |"), "- [ ] a\n\n|");
        assert_eq!(press("> - a\n> - |"), "> - a\n>\n> |");
        // Already apart from what is above, it needs no other empty line.
        assert_eq!(press("- a\n\n- |"), "- a\n\n|");
        assert_eq!(press("- |"), "|");
    }

    #[test]
    fn enter_on_an_empty_item_in_a_list_in_a_list_steps_out() {
        assert_eq!(press("- a\n  - b\n  - |"), "- a\n  - b\n- |");
        assert_eq!(press("3. a\n   - b\n   - |"), "3. a\n   - b\n4. |");
        assert_eq!(press("- a\n\t- [x] b\n\t- [ ] |"), "- a\n\t- [x] b\n- |");
        assert_eq!(press("- a\n\n  - b\n\n  - |"), "- a\n\n  - b\n\n- |");
        // With nothing to step out to, it ends.
        assert_eq!(press("- a\n\ntext\n\n  - |"), "- a\n\ntext\n\n|");
        assert_eq!(press("text\n\n  - |"), "text\n\n|");
    }

    #[test]
    fn what_only_looks_like_an_item_is_left_alone() {
        for text in [
            "-a|",
            "- - -|",
            "* * *|",
            "---|",
            "1.a|",
            "2026|",
            "1234567890. a|",
            "a - b|",
            "|",
        ] {
            assert_eq!(press(text), text.replace('|', "\n|"), "{text}");
        }
        assert_eq!(press("```\n- a|\n```"), "```\n- a\n|\n```");
        assert_eq!(press("```\nx\n```\n- a|"), "```\nx\n```\n- a\n- |");
        assert_eq!(press("~~~~\n~~~\n- a|"), "~~~~\n~~~\n- a\n|");
        assert_eq!(press("- ```\n  - a|"), "- ```\n  - a\n|");
        // A bold start is no bullet.
        assert_eq!(press("**a**|"), "**a**\n|");
    }
}

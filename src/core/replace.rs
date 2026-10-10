//! Finding and replacing literal text across a document.
//!
//! Replace is deliberately literal and case-sensitive: the reader shows the
//! occurrence, a human ticks the ones to change, and the new text is built by
//! splicing the checked byte ranges. Nothing here touches files or the
//! terminal, so it is unit-testable.

/// One occurrence of a needle in a document, as a byte range plus its 1-based
/// line and character column for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub column: usize,
}

/// The 1-based line a byte offset sits on.
fn line_of(text: &str, offset: usize) -> usize {
    text[..offset].bytes().filter(|b| *b == b'\n').count() + 1
}

/// The 1-based character column a byte offset sits at.
fn column_of(text: &str, offset: usize) -> usize {
    let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    text[line_start..offset].chars().count() + 1
}

/// Every non-overlapping occurrence of `needle`, left to right. An empty
/// needle finds nothing.
pub fn find_occurrences(text: &str, needle: &str) -> Vec<Occurrence> {
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    let mut from = 0;
    while let Some(relative) = text[from..].find(needle) {
        let start = from + relative;
        let end = start + needle.len();
        out.push(Occurrence {
            start,
            end,
            line: line_of(text, start),
            column: column_of(text, start),
        });
        from = end;
    }
    out
}

/// Build the new text by replacing the occurrences flagged `true` in `checked`
/// (which parallels `occurrences`), returning the count applied. Ranges must be
/// in order, which [`find_occurrences`] guarantees.
pub fn apply_selected(
    text: &str,
    occurrences: &[Occurrence],
    checked: &[bool],
    replacement: &str,
) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut count = 0;
    for (occurrence, &on) in occurrences.iter().zip(checked) {
        if !on || occurrence.start < cursor {
            continue;
        }
        out.push_str(&text[cursor..occurrence.start]);
        out.push_str(replacement);
        cursor = occurrence.end;
        count += 1;
    }
    out.push_str(&text[cursor..]);
    (out, count)
}

/// The text of the 1-based `line`, without its newline, for a preview row.
pub fn line_text(text: &str, line: usize) -> &str {
    text.lines().nth(line.saturating_sub(1)).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_non_overlapping_occurrences_with_positions() {
        let text = "alpha beta\nbeta gamma beta\n";
        let found = find_occurrences(text, "beta");
        assert_eq!(found.len(), 3);
        assert_eq!((found[0].line, found[0].column), (1, 7));
        assert_eq!((found[1].line, found[1].column), (2, 1));
        assert_eq!((found[2].line, found[2].column), (2, 12));
    }

    #[test]
    fn empty_needle_finds_nothing() {
        assert!(find_occurrences("anything", "").is_empty());
    }

    #[test]
    fn only_checked_occurrences_are_replaced() {
        let text = "x y x y x";
        let found = find_occurrences(text, "x");
        assert_eq!(found.len(), 3);
        let (out, count) = apply_selected(text, &found, &[true, false, true], "Z");
        assert_eq!(count, 2);
        assert_eq!(out, "Z y x y Z");
    }

    #[test]
    fn replacing_with_a_longer_needle_keeps_offsets_consistent() {
        let text = "a b a b";
        let found = find_occurrences(text, "a");
        let (out, count) = apply_selected(text, &found, &[true, true], "long");
        assert_eq!(count, 2);
        assert_eq!(out, "long b long b");
    }

    #[test]
    fn line_text_returns_the_requested_line() {
        let text = "one\ntwo\nthree";
        assert_eq!(line_text(text, 2), "two");
        assert_eq!(line_text(text, 99), "");
    }
}

//! In-file search over the stored source lines (the bytes the file was read
//! as), so reported lines are file lines even when soft wrap moves them in the
//! view.
//!
//! The query is a regular expression, matched without regard to case. A query
//! that does not compile - which is every query between typing `(` and typing
//! `)` - is searched as literal text instead, and the [`Pattern`] says so, so
//! the incremental highlight keeps working while the pattern is half-typed.
//! Both are the same engine: the literal form is the query escaped.

use regex_lite::{Regex, RegexBuilder};

/// One occurrence of the query in the stored source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    /// 1-based source line.
    pub line: usize,
    /// Byte offset of the match start in that line.
    pub byte_start: usize,
    /// Byte offset one past the match end in that line.
    pub byte_end: usize,
}

/// A compiled query: a case-insensitive regular expression, or the query as
/// literal text when it was not one.
#[derive(Debug, Clone)]
pub struct Pattern {
    regex: Regex,
    literal: bool,
}

impl Pattern {
    /// Compile `query`. `None` for an empty query, which matches nothing and
    /// should highlight nothing rather than everything.
    pub fn new(query: &str) -> Option<Pattern> {
        if query.is_empty() {
            return None;
        }
        if let Ok(regex) = compile(query) {
            return Some(Pattern {
                regex,
                literal: false,
            });
        }
        // Escaped, the query cannot fail to compile; the expect is a
        // statement about the escape, not a guess about the input.
        let regex = compile(&regex_lite::escape(query))
            .expect("an escaped query is a valid regular expression");
        Some(Pattern {
            regex,
            literal: true,
        })
    }

    /// Whether the query was searched as text because it did not compile.
    pub fn is_literal(&self) -> bool {
        self.literal
    }

    /// Every match in `lines`, in document order. A match that is empty -
    /// `a*` matches nothing at every position - is not a match anyone can
    /// see or jump to, and is left out.
    pub fn find_in_lines(&self, lines: &[String]) -> Vec<SearchMatch> {
        let mut out = Vec::new();
        for (line_index, line) in lines.iter().enumerate() {
            out.extend(
                self.byte_ranges(line)
                    .map(|(byte_start, byte_end)| SearchMatch {
                        line: line_index + 1,
                        byte_start,
                        byte_end,
                    }),
            );
        }
        out
    }

    /// The non-empty matches in `text` as character index ranges, which is
    /// what a painter counting cells wants. The painter matches the rendered
    /// row rather than the source line, so a hit inside `**strong**` is
    /// highlighted where the word is drawn and not where its asterisks were.
    pub fn char_ranges(&self, text: &str) -> Vec<(usize, usize)> {
        if text.is_empty() {
            return Vec::new();
        }
        // Byte offset to character index, for every boundary including the
        // end. A match end can be `text.len()`.
        let mut char_at_byte = vec![0usize; text.len() + 1];
        for (index, (byte, _)) in text.char_indices().enumerate() {
            char_at_byte[byte] = index;
        }
        char_at_byte[text.len()] = text.chars().count();
        self.byte_ranges(text)
            .map(|(from, to)| (char_at_byte[from], char_at_byte[to]))
            .collect()
    }

    fn byte_ranges<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (usize, usize)> + 'a {
        self.regex
            .find_iter(text)
            .filter(|found| !found.is_empty())
            .map(|found| (found.start(), found.end()))
    }
}

fn compile(query: &str) -> Result<Regex, regex_lite::Error> {
    RegexBuilder::new(query).case_insensitive(true).build()
}

/// Find every occurrence of `query` in `lines`: the one-call form of
/// [`Pattern::find_in_lines`].
pub fn find_in_lines(query: &str, lines: &[String]) -> Vec<SearchMatch> {
    Pattern::new(query)
        .map(|pattern| pattern.find_in_lines(lines))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{Pattern, find_in_lines};

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(String::from).collect()
    }

    #[test]
    fn matches_are_case_insensitive_and_report_file_lines() {
        let lines = lines("Has a word.\nANOTHER line\nlast");
        let matches = find_in_lines("word", &lines);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].line, 1);
        assert_eq!(
            &lines[0][matches[0].byte_start..matches[0].byte_end],
            "word"
        );
        assert_eq!(find_in_lines("another", &lines)[0].line, 2);
    }

    #[test]
    fn finds_every_occurrence_on_one_line() {
        let lines = lines("xaaay aa z");
        let matches = find_in_lines("aa", &lines);
        assert_eq!(matches.len(), 2);
        assert_eq!(&lines[0][matches[0].byte_start..matches[0].byte_end], "aa");
        assert_eq!(&lines[0][matches[1].byte_start..matches[1].byte_end], "aa");
        assert_eq!(matches[0].byte_start, 1);
        assert_eq!(matches[1].byte_start, 6);
    }

    #[test]
    fn an_empty_query_matches_nothing() {
        assert!(Pattern::new("").is_none());
        assert!(find_in_lines("", &lines("anything")).is_empty());
    }

    #[test]
    fn the_query_is_a_regular_expression() {
        let lines = lines("colour and color\nnothing here\nline 42 ends");
        let matches = find_in_lines("colou?r", &lines);
        assert_eq!(matches.len(), 2);
        assert_eq!(
            &lines[0][matches[1].byte_start..matches[1].byte_end],
            "color"
        );
        let matches = find_in_lines(r"\d+", &lines);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].line, 3);
        let matches = find_in_lines("^line", &lines);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].line, 3);
        assert!(!Pattern::new("colou?r").unwrap().is_literal());
    }

    #[test]
    fn a_query_that_does_not_compile_is_searched_as_text() {
        let lines = lines("call f(x) here\nand (x\nplain");
        let pattern = Pattern::new("(x").unwrap();
        assert!(pattern.is_literal());
        let matches = pattern.find_in_lines(&lines);
        assert_eq!(matches.len(), 2);
        assert_eq!(&lines[0][matches[0].byte_start..matches[0].byte_end], "(x");
        assert_eq!(matches[1].line, 2);
        // Closing it makes it a group again.
        let pattern = Pattern::new("(x)").unwrap();
        assert!(!pattern.is_literal());
        assert_eq!(pattern.find_in_lines(&lines).len(), 2);
        // A bare `*` and a bare `[` are the other two a reader types often.
        assert!(Pattern::new("*").unwrap().is_literal());
        assert!(Pattern::new("[a").unwrap().is_literal());
    }

    #[test]
    fn empty_matches_are_not_matches() {
        // `a*` matches the empty string everywhere; only the `aa` counts.
        let lines = lines("xaay");
        let matches = find_in_lines("a*", &lines);
        assert_eq!(matches.len(), 1);
        assert_eq!((matches[0].byte_start, matches[0].byte_end), (1, 3));
        assert!(find_in_lines("^", &lines).is_empty());
    }

    #[test]
    fn char_ranges_count_characters_not_bytes() {
        let pattern = Pattern::new("an").unwrap();
        assert_eq!(pattern.char_ranges("banana"), vec![(1, 3), (3, 5)]);
        assert!(pattern.char_ranges("").is_empty());
        assert!(Pattern::new("zzz").unwrap().char_ranges("text").is_empty());
        // Two wide characters before the hit: byte 6, character 2.
        let pattern = Pattern::new("ab").unwrap();
        assert_eq!(pattern.char_ranges("日本ab"), vec![(2, 4)]);
        // A hit at the very end, where the end offset is `text.len()`.
        assert_eq!(pattern.char_ranges("éab"), vec![(1, 3)]);
        // A regex that spans a multibyte character.
        let pattern = Pattern::new("a.b").unwrap();
        assert_eq!(pattern.char_ranges("xaébx"), vec![(1, 4)]);
    }

    #[test]
    fn case_folding_is_ascii_only() {
        // regex-lite folds case in ASCII and nowhere else, so `école` does
        // not find `ÉCOLE`. Recorded rather than fixed: the full `regex`
        // crate with `unicode-case` folds everything and was measured at
        // 570KB and two more crates on a 2.1MB binary, against 78KB and
        // none for this. The swap is one dependency line and one `use`.
        let lines = lines("Ärger\nÉCOLE\nWORD");
        assert_eq!(find_in_lines("word", &lines).len(), 1);
        assert_eq!(find_in_lines("Ärger", &lines).len(), 1);
        assert_eq!(find_in_lines("ärger", &lines).len(), 0);
    }
}

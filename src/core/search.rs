//! In-file search over the stored source lines (the bytes the file was read
//! as), so reported lines are file lines even when soft wrap moves them in the
//! view. Matching is case-insensitive plain substring; regex arrives later.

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

/// Find every case-insensitive occurrence of `query` in `lines`.
pub fn find_in_lines(query: &str, lines: &[String]) -> Vec<SearchMatch> {
    if query.is_empty() {
        return Vec::new();
    }
    let query_chars: Vec<char> = query.chars().collect();
    let mut out = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let char_to_byte: Vec<usize> = line.char_indices().map(|(byte, _)| byte).collect();
        let mut i = 0;
        while i + query_chars.len() <= chars.len() {
            let matched =
                (0..query_chars.len()).all(|k| lowercase_eq(chars[i + k], query_chars[k]));
            if matched {
                let start = char_to_byte[i];
                let end = char_to_byte
                    .get(i + query_chars.len())
                    .copied()
                    .unwrap_or(line.len());
                out.push(SearchMatch {
                    line: line_index + 1,
                    byte_start: start,
                    byte_end: end,
                });
                i += query_chars.len();
            } else {
                i += 1;
            }
        }
    }
    out
}

fn lowercase_eq(a: char, b: char) -> bool {
    a.to_lowercase().collect::<String>() == b.to_lowercase().collect::<String>()
}

#[cfg(test)]
mod tests {
    use super::find_in_lines;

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
    }

    #[test]
    fn finds_every_occurrence_on_one_line() {
        let lines = lines("xaaay aa z");
        let matches = find_in_lines("aa", &lines);
        assert_eq!(matches.len(), 2);
        assert_eq!(&lines[0][matches[0].byte_start..matches[0].byte_end], "aa");
        assert_eq!(&lines[0][matches[1].byte_start..matches[1].byte_end], "aa");
    }

    #[test]
    fn empty_query_matches_nothing() {
        assert!(find_in_lines("", &lines("anything")).is_empty());
    }

    #[test]
    fn case_insensitivity_with_unicode_text() {
        let lines = lines("café du jour");
        let matches = find_in_lines("CAFÉ", &lines);
        assert_eq!(matches.len(), 1);
        assert_eq!(
            &lines[0][matches[0].byte_start..matches[0].byte_end],
            "café"
        );
        assert_eq!(matches[0].byte_end - matches[0].byte_start, "café".len());
    }
}

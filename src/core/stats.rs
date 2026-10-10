//! Reading statistics computed straight from the stored text.

/// Word, character and reading-time counts for a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadingStats {
    /// Whitespace-delimited words.
    pub words: usize,
    /// Non-whitespace characters.
    pub chars: usize,
    /// Source lines.
    pub lines: usize,
    /// Estimated reading time in minutes at ~200 wpm.
    pub read_minutes: usize,
}

/// Compute reading statistics for `text`.
pub fn compute(text: &str) -> ReadingStats {
    let words = text.split_whitespace().count();
    let chars = text.chars().filter(|c| !c.is_whitespace()).count();
    let lines = text.lines().count();
    let read_minutes = if words == 0 {
        0
    } else {
        words.div_ceil(200).max(1)
    };
    ReadingStats {
        words,
        chars,
        lines,
        read_minutes,
    }
}

#[cfg(test)]
mod tests {
    use super::compute;

    #[test]
    fn counts_words_chars_and_lines() {
        let stats = compute("one two three\nfour\n");
        assert_eq!(stats.words, 4);
        assert_eq!(stats.chars, 15);
        assert_eq!(stats.lines, 2);
        assert_eq!(stats.read_minutes, 1);
    }

    #[test]
    fn minutes_round_up_at_200wpm() {
        let text = (0..201)
            .map(|i| format!("w{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(compute(&text).read_minutes, 2);
    }

    #[test]
    fn empty_text_has_zero_stats() {
        let stats = compute("");
        assert_eq!(stats.words, 0);
        assert_eq!(stats.chars, 0);
        assert_eq!(stats.lines, 0);
        assert_eq!(stats.read_minutes, 0);
    }
}

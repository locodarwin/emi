//! Early structural diagnostics: unclosed code fences and malformed tables.
//!
//! comrak is deliberately lenient and reports no per-document errors, so emi
//! scans the stored source for the structural mistakes that make reading
//! harder. A proper *parser error* channel does not exist in the crate; when
//! one appears upstream we surface it here.

/// Severity of a diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Warning,
}

/// One problem found in the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// 1-based source line the problem starts on.
    pub line: usize,
    pub severity: Severity,
    pub message: String,
    /// The misspelled word, when this is a spelling problem: what `a` in
    /// the diagnostics overlay adds to the word list.
    pub word: Option<String>,
}

/// Every problem in one buffer, in the order a reader meets them: the
/// structural scan over the source plus the links that resolve to nothing.
///
/// The two were combined by each caller, in the same two lines, and the
/// result was every structural problem followed by every broken link
/// whatever their line numbers. An overlay listing problems is read top to
/// bottom against a document read top to bottom, so it is sorted by line
/// here, once.
pub fn for_buffer(
    text: &str,
    current_file: &std::path::Path,
    root: &std::path::Path,
    links: &[crate::core::model::LinkEntry],
) -> Vec<Diagnostic> {
    let mut out = scan(text);
    out.extend(broken_links(current_file, root, links));
    out.sort_by_key(|diagnostic| diagnostic.line);
    out
}

/// Scan `text` for structural problems.
pub fn scan(text: &str) -> Vec<Diagnostic> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let (fenced, unclosed) = fenced_regions(&lines);
    if let Some((marker, line)) = unclosed {
        out.push(Diagnostic {
            line,
            severity: Severity::Warning,
            message: format!("unclosed code fence (`{marker}` never closes)"),
            word: None,
        });
    }
    scan_tables(&lines, &fenced, &mut out);
    out.sort_by_key(|diagnostic| diagnostic.line);
    out
}

/// Walk the fences once, answering both questions anyone has about them:
/// which lines sit inside a fenced block, fence lines included, and the line
/// of a fence that never closes.
///
/// Both callers need the same rule, and the table scan needs it because a
/// document about markdown is full of tables that are examples rather than
/// tables. emi's own README reported twenty-five problems in a code block
/// drawing a picture of emi.
fn fenced_regions(lines: &[&str]) -> (Vec<bool>, Option<(char, usize)>) {
    let mut inside = vec![false; lines.len()];
    let mut open: Option<(char, usize, usize)> = None; // (marker, len, line)
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let Some(marker) = trimmed.chars().next() else {
            continue;
        };
        let fence = (marker == '`' || marker == '~') && {
            let len = trimmed.chars().take_while(|c| *c == marker).count();
            len >= 3
        };
        if !fence {
            inside[i] = open.is_some();
            continue;
        }
        let len = trimmed.chars().take_while(|c| *c == marker).count();
        match open {
            // A fence of the same marker that is long enough closes an
            // opening fence; anything else is content inside it.
            Some((open_marker, open_len, _)) if open_marker == marker && len >= open_len => {
                inside[i] = true;
                open = None;
            }
            Some(_) => inside[i] = true,
            None => {
                inside[i] = true;
                open = Some((marker, len, i + 1));
            }
        }
    }
    let unclosed = open.map(|(marker, _, line)| (marker, line));
    (inside, unclosed)
}

/// Report table body rows whose cell count disagrees with the delimiter row.
///
/// This is a light heuristic: a delimiter row (only `-`/`:`/space cells) that
/// follows a `|`-delimited header starts a table region; each following
/// `|`-delimited row must have the same number of cells.
fn scan_tables(lines: &[&str], fenced: &[bool], out: &mut Vec<Diagnostic>) {
    for (i, line) in lines.iter().enumerate() {
        if fenced[i] || !is_delimiter_row(line) {
            continue;
        }
        if i == 0 || !looks_like_table_row(lines[i - 1]) || is_delimiter_row(lines[i - 1]) {
            continue;
        }
        let columns = cell_count(line);
        let mut j = i + 1;
        while j < lines.len() && !fenced[j] && looks_like_table_row(lines[j]) {
            if !is_delimiter_row(lines[j]) {
                let cells = cell_count(lines[j]);
                if cells != columns {
                    out.push(Diagnostic {
                        line: j + 1,
                        severity: Severity::Warning,
                        message: format!(
                            "table row has {cells} cells, delimiter row has {columns}"
                        ),
                        word: None,
                    });
                }
            }
            j += 1;
        }
    }
}

/// A row recognized as a table row: `|`-delimited with at least two pipes.
fn looks_like_table_row(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with('|') && trimmed.matches('|').count() >= 2
}

/// A delimiter row's every cell is dashes, with optional colons. An empty
/// cell is not one: a row of `|` and spaces is a blank line in a drawing, and
/// treating it as a delimiter row started a table region wherever one
/// appeared and reported every row after it as malformed.
fn is_delimiter_row(line: &str) -> bool {
    if !looks_like_table_row(line) {
        return false;
    }
    let cells = cells(line);
    !cells.is_empty() && cells.iter().all(|cell| is_delimiter_cell(cell))
}

/// A row's cells, without the empties that sit outside its outer pipes.
/// Both `| a | b |` and `| a | b` hold two.
///
/// A `\|` is an escaped pipe inside a cell rather than a cell boundary, which
/// is how a table documents a command spelled `plain|ansi|source`. Splitting
/// on it counted that row as four cells against a two-cell delimiter row, and
/// said emi's own README held a malformed table.
fn cells(line: &str) -> Vec<&str> {
    let trimmed = line.trim();
    let bytes = trimmed.as_bytes();
    let mut parts: Vec<&str> = Vec::new();
    let mut start = 0;
    for (at, ch) in trimmed.char_indices() {
        // A backslash is ASCII, so a byte before a `|` that is not one is
        // never the tail of a multi-byte character.
        if ch == '|' && (at == 0 || bytes[at - 1] != b'\\') {
            parts.push(trimmed[start..at].trim());
            start = at + 1;
        }
    }
    parts.push(trimmed[start..].trim());
    if parts.first().is_some_and(|cell| cell.is_empty()) {
        parts.remove(0);
    }
    if parts.last().is_some_and(|cell| cell.is_empty()) {
        parts.pop();
    }
    parts
}

fn is_delimiter_cell(cell: &str) -> bool {
    let dashes = cell.trim_matches(':');
    !dashes.is_empty() && dashes.chars().all(|c| c == '-')
}

/// The number of cells in a `|`-delimited row.
fn cell_count(line: &str) -> usize {
    cells(line).len()
}

/// Report internal links whose target resolves to a file that does not exist.
/// External URLs and in-document anchors are not links to missing files, so
/// they are skipped; duplicate targets on one line are folded together.
pub fn broken_links(
    current_file: &std::path::Path,
    root: &std::path::Path,
    links: &[crate::core::model::LinkEntry],
) -> Vec<Diagnostic> {
    use crate::core::links::{self, Resolution};
    use std::collections::HashSet;

    let mut out = Vec::new();
    let mut seen: HashSet<(usize, &str)> = HashSet::new();
    // One tree for every link: the fallback for a bare name walks it.
    let tree = links::Tree::new(root);
    for link in links {
        if let Resolution::Missing(_) = links::resolve_in(&tree, current_file, &link.target)
            && seen.insert((link.source_line, link.target.as_str()))
        {
            out.push(Diagnostic {
                line: link.source_line,
                severity: Severity::Warning,
                message: format!("broken link: {}", link.target),
                word: None,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::scan;

    fn messages(text: &str) -> Vec<(usize, String)> {
        scan(text)
            .into_iter()
            .map(|d| (d.line, d.message))
            .collect()
    }

    #[test]
    fn unclosed_fence_is_reported_at_opening_line() {
        let text = "before\n\n```rust\nfn main() {}\n";
        assert_eq!(
            messages(text),
            vec![(3, "unclosed code fence (``` never closes)".to_string())]
        );
    }

    #[test]
    fn closed_fence_is_clean() {
        let text = "```\ncode\n```\n";
        assert!(scan(text).is_empty());
    }

    #[test]
    fn mismatched_table_row_is_reported() {
        let text = "| a | b |\n|---|---|\n| x | y | extra |\n";
        assert_eq!(
            messages(text),
            vec![(3, "table row has 3 cells, delimiter row has 2".to_string())]
        );
    }

    #[test]
    fn aligned_table_is_clean() {
        let text = "| a | b |\n|---|---|\n| x | y |\n";
        assert!(scan(text).is_empty());
    }

    #[test]
    fn pipes_outside_tables_are_ignored() {
        let text = "a | b is prose\n\n| a | b |\n|---|---|\n| x | y |\n";
        assert!(scan(text).is_empty());
    }

    #[test]
    fn a_table_inside_a_code_fence_is_an_example_and_not_a_table() {
        // A document about markdown is full of tables that are pictures of
        // tables. emi's own README drew its screen in a code block and was
        // told it had twenty-five problems.
        let text = "```text\n| a | b | c | d |\n| --- | --- |\n| 1 | 2 | 3 | 4 |\n```\n";
        assert!(messages(text).is_empty(), "{:?}", messages(text));
    }

    #[test]
    fn a_row_of_pipes_and_spaces_does_not_start_a_table() {
        // The blank line of a drawn frame. Read as a delimiter row it made
        // every row after it a malformed table row, several times over.
        let text = "| head | row |\n|      |     |\n| a | b | c |\n";
        assert!(messages(text).is_empty(), "{:?}", messages(text));
    }

    #[test]
    fn a_table_without_trailing_pipes_counts_its_cells_correctly() {
        // `| a | b` is two cells, and counting the pipes minus one said one.
        let text = "| a | b\n| --- | ---\n| 1 | 2\n";
        assert!(messages(text).is_empty(), "{:?}", messages(text));
        let bad = "| a | b\n| --- | ---\n| 1 | 2 | 3\n";
        assert_eq!(
            messages(bad),
            vec![(3, "table row has 3 cells, delimiter row has 2".to_string())]
        );
    }

    #[test]
    fn an_escaped_pipe_stays_inside_its_cell() {
        // How a table documents a command spelled `plain|ansi|source`.
        let text = "| Command | Does |\n| --- | --- |\n| `:copy a\\|b\\|c` | copies |\n";
        assert!(messages(text).is_empty(), "{:?}", messages(text));
    }

    #[test]
    fn clean_document_is_clean() {
        let text = "# Title\n\nSome prose with `code`.\n\n- one\n- two\n";
        assert!(scan(text).is_empty());
    }

    #[test]
    fn broken_links_reports_only_missing_internal_targets() {
        use super::broken_links;
        use crate::core::model::LinkEntry;
        use std::path::Path;
        use std::sync::atomic::{AtomicUsize, Ordering};

        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("emi-diag-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("notes")).expect("root");
        std::fs::write(root.join("notes/a.md"), "# x\n").expect("a");
        std::fs::write(root.join("notes/b.md"), "# y\n").expect("b");
        let current = root.join("notes/a.md");
        let links = vec![
            LinkEntry {
                text: "b".to_string(),
                target: "b.md".to_string(),
                source_line: 2,
            },
            LinkEntry {
                text: "gone".to_string(),
                target: "gone.md".to_string(),
                source_line: 3,
            },
            LinkEntry {
                text: "site".to_string(),
                target: "https://example.com".to_string(),
                source_line: 4,
            },
            LinkEntry {
                text: "anchor".to_string(),
                target: "#section".to_string(),
                source_line: 5,
            },
        ];
        let found = broken_links(Path::new(&current), Path::new(&root), &links);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].line, 3);
        assert_eq!(found[0].message, "broken link: gone.md");
        let _ = std::fs::remove_dir_all(root);
    }
}

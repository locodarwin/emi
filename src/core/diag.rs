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
}

/// Scan `text` for structural problems.
pub fn scan(text: &str) -> Vec<Diagnostic> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    scan_fences(&lines, &mut out);
    scan_tables(&lines, &mut out);
    out
}

/// Report a code fence that opens but never closes by end of file.
fn scan_fences(lines: &[&str], out: &mut Vec<Diagnostic>) {
    let mut open: Option<(char, usize, usize)> = None; // (marker, len, line)
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let marker = trimmed.chars().next();
        let Some(marker) = marker else {
            continue;
        };
        if (marker == '`' || marker == '~') && trimmed.len() >= 3 {
            let len = trimmed.chars().take_while(|c| *c == marker).count();
            if len < 3 {
                continue;
            }
            if let Some((open_marker, open_len, _line)) = open {
                // A fence of the same marker that is long enough closes an
                // opening fence; anything else is content inside it.
                if open_marker == marker && len >= open_len {
                    open = None;
                }
            } else {
                open = Some((marker, len, i + 1));
            }
        }
    }
    if let Some((marker, _, line)) = open {
        out.push(Diagnostic {
            line,
            severity: Severity::Warning,
            message: format!("unclosed code fence (`{marker}` never closes)"),
        });
    }
}

/// Report table body rows whose cell count disagrees with the delimiter row.
///
/// This is a light heuristic: a delimiter row (only `-`/`:`/space cells) that
/// follows a `|`-delimited header starts a table region; each following
/// `|`-delimited row must have the same number of cells.
fn scan_tables(lines: &[&str], out: &mut Vec<Diagnostic>) {
    for (i, line) in lines.iter().enumerate() {
        if !is_delimiter_row(line) {
            continue;
        }
        if i == 0 || !looks_like_table_row(lines[i - 1]) || is_delimiter_row(lines[i - 1]) {
            continue;
        }
        let columns = cell_count(line);
        let mut j = i + 1;
        while j < lines.len() && looks_like_table_row(lines[j]) {
            if !is_delimiter_row(lines[j]) {
                let cells = cell_count(lines[j]);
                if cells != columns {
                    out.push(Diagnostic {
                        line: j + 1,
                        severity: Severity::Warning,
                        message: format!(
                            "table row has {cells} cells, delimiter row has {columns}"
                        ),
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

/// A delimiter row's cells are only dashes, colons, or empty.
fn is_delimiter_row(line: &str) -> bool {
    if !looks_like_table_row(line) {
        return false;
    }
    line.trim_start()
        .split('|')
        .map(str::trim)
        .all(|cell| cell.is_empty() || is_delimiter_cell(cell))
}

fn is_delimiter_cell(cell: &str) -> bool {
    let dashes = cell.trim_matches(':');
    !dashes.is_empty() && dashes.chars().all(|c| c == '-')
}

/// The number of cells in a `|`-delimited row.
fn cell_count(line: &str) -> usize {
    line.trim_start().matches('|').count() - 1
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
    for link in links {
        if let Resolution::Missing(_) = links::resolve(current_file, root, &link.target)
            && seen.insert((link.source_line, link.target.as_str()))
        {
            out.push(Diagnostic {
                line: link.source_line,
                severity: Severity::Warning,
                message: format!("broken link: {}", link.target),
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

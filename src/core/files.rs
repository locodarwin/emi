//! Filesystem navigation for the file browser and the fuzzy picker.
//!
//! The tree root is the directory of the first file opened (config later).
//! Everything here is pure: directory listing and a small subsequence scorer,
//! so it is unit-testable without touching the terminal.

use std::path::{Path, PathBuf};

/// A directory entry relevant to the browser: a directory or a markdown file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub path: PathBuf,
}

pub fn is_markdown_path(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("md" | "markdown")
    )
}

/// Every markdown file under `root`, sorted by path. Dot-directories (`.git`,
/// `.obsidian`, ...) are skipped.
pub fn scan_markdown(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(read_dir) = std::fs::read_dir(dir) else {
            return;
        };
        let mut children: Vec<PathBuf> = Vec::new();
        for entry in read_dir.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            children.push(entry.path());
        }
        children.sort();
        for path in children {
            if path.is_dir() {
                walk(&path, out);
            } else if is_markdown_path(&path) {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

/// Sorted entries of `dir`: directories first, then markdown files, each
/// alphabetically. Dot-entries are skipped; an unreadable directory yields an
/// empty list.
pub fn dir_entries(dir: &Path) -> Vec<Entry> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in read_dir.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            dirs.push(Entry {
                name: name.to_string(),
                is_dir: true,
                path,
            });
        } else if is_markdown_path(&path) {
            files.push(Entry {
                name: name.to_string(),
                is_dir: false,
                path,
            });
        }
    }
    dirs.sort_by(|a, b| a.name.cmp(&b.name));
    files.sort_by(|a, b| a.name.cmp(&b.name));
    dirs.extend(files);
    dirs
}

/// Rank `candidates` against `query` with a subsequence match: the query's
/// characters must appear in order inside the candidate (case-insensitive).
/// Better matches come first: boundary hits score high, later matches are
/// penalized. An empty query returns every index in order.
pub fn fuzzy_match(query: &str, candidates: &[String]) -> Vec<usize> {
    if candidates.is_empty() {
        return Vec::new();
    }
    if query.is_empty() {
        return (0..candidates.len()).collect();
    }
    let query = query.to_lowercase();
    let mut scored: Vec<(i64, usize, &str)> = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let lowered = candidate.to_lowercase();
        if let Some(score) = subsequence_score(&query, &lowered) {
            scored.push((score, index, candidate.as_str()));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(b.2)));
    scored.into_iter().map(|(_, index, _)| index).collect()
}

/// A char after one of these is a word-boundary hit worth a bonus.
fn is_boundary(previous: Option<char>) -> bool {
    matches!(previous, None | Some('/' | '-' | '_' | ' ' | '.'))
}

/// Score a candidate that contains `query` as a subsequence, or `None` when it
/// does not.
///
/// The query can usually be laid over the candidate in more than one way,
/// and the leftmost way is often the worst: `brow` over
/// `f86b/scratch/browser.md` takes the `b` in the directory and then has to
/// reach the rest from there, which scores the real `browser` no better than
/// `overview.md` in the same directory. So every place the query could start
/// is tried, greedily from there, and the best alignment is the score.
fn subsequence_score(query: &str, lower: &str) -> Option<i64> {
    let first = query.chars().next()?;
    lower
        .char_indices()
        .filter(|(_, c)| *c == first)
        .filter_map(|(start, _)| alignment_score(query, lower, start))
        .max()
}

/// The score of the greedy alignment of `query` over `lower` that begins at
/// byte `start`, or `None` when the query does not fit from there.
fn alignment_score(query: &str, lower: &str, start: usize) -> Option<i64> {
    let query_len = query.chars().count();
    let mut query_chars = query.chars();
    let mut needle = query_chars.next()?;
    let mut matched: Vec<usize> = Vec::new();
    for (index, c) in lower[start..].char_indices() {
        if c == needle {
            matched.push(start + index);
            if let Some(next) = query_chars.next() {
                needle = next;
            } else {
                break;
            }
        }
    }
    if matched.len() != query_len {
        return None;
    }
    let first = matched[0];
    let last = matched[matched.len() - 1];
    let boundary_hits = matched
        .iter()
        .filter(|index| {
            let index = **index;
            index == 0 || is_boundary(lower.chars().nth(index - 1))
        })
        .count();
    Some(
        (boundary_hits as i64) * 50
            - ((last - first) as i64)
            - (first as i64)
            - (lower.len() as i64),
    )
}

/// A full-text hit: which file, which 1-based source line, and the line text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHit {
    pub path: PathBuf,
    pub line: usize,
    pub text: String,
}

/// Full-text search for `query` across every markdown file under `root`,
/// case-insensitively, in file order and then line order. Stops once `max_hits`
/// hits are collected so a common word cannot balloon the overlay.
pub fn search_tree(root: &Path, query: &str, max_hits: usize) -> Vec<FileHit> {
    let mut hits = Vec::new();
    if query.is_empty() || max_hits == 0 {
        return hits;
    }
    let needle = query.to_lowercase();
    for path in scan_markdown(root) {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (index, line) in text.lines().enumerate() {
            if line.to_lowercase().contains(&needle) {
                hits.push(FileHit {
                    path: path.clone(),
                    line: index + 1,
                    text: line.trim().to_string(),
                });
                if hits.len() >= max_hits {
                    return hits;
                }
            }
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A scratch directory with the given tree of files; directories are given
    /// as trailing slashes.
    fn scratch_tree(spec: &[&str]) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("emi-files-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create scratch root");
        for item in spec {
            let path = root.join(item);
            if item.ends_with('/') {
                std::fs::create_dir_all(&path).expect("create dir");
            } else {
                std::fs::create_dir_all(path.parent().expect("parent")).expect("parent");
                std::fs::write(&path, "# x\n").expect("write file");
            }
        }
        root
    }

    #[test]
    fn scan_finds_markdown_recursively_and_sorted() {
        let root = scratch_tree(&[
            "notes/emi.md",
            "notes/b.md",
            "docs/a.md",
            "README.md",
            ".git/config",
            "notes/.hidden/x.md",
            "notes/other.txt",
        ]);
        let found = scan_markdown(&root);
        let rel: Vec<String> = found
            .iter()
            .map(|p| p.strip_prefix(&root).unwrap().display().to_string())
            .collect();
        assert_eq!(
            rel,
            vec!["README.md", "docs/a.md", "notes/b.md", "notes/emi.md"]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn dir_entries_list_dirs_then_markdown_files() {
        let root = scratch_tree(&["notes/emi.md", "zz.log", "b.md", "a.md", "sub/x.md"]);
        let entries = dir_entries(&root);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["notes", "sub", "a.md", "b.md"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fuzzy_ranks_boundary_matches_first() {
        let candidates = vec![
            "README.md".to_string(),
            "docs/handoff.md".to_string(),
            "docs/release-notes.md".to_string(),
        ];
        let idx = fuzzy_match("read", &candidates);
        // README (boundary hit at the start) outranks the infix match in
        // release-notes; handoff.md has no match at all.
        assert_eq!(idx.first(), Some(&0));
        assert!(!idx.contains(&1), "docs/handoff.md must not match read");
    }

    #[test]
    fn fuzzy_is_case_insensitive_and_order_free_over_empty() {
        let candidates = vec!["README.md".to_string(), "ROADMAP.md".to_string()];
        assert_eq!(fuzzy_match("", &candidates), vec![0, 1]);
        let idx = fuzzy_match("readme", &candidates);
        assert_eq!(idx, vec![0]);
    }

    #[test]
    fn fuzzy_takes_the_best_alignment_not_the_leftmost() {
        // Both live under a directory with a `b` in its name. The leftmost
        // alignment of "brow" over browser.md used that `b` and then crawled
        // to the file name, scoring no better than overview.md, which only
        // matches through the directory at all.
        let candidates = vec![
            "f86b-4453/overview.md".to_string(),
            "f86b-4453/browser.md".to_string(),
        ];
        let idx = fuzzy_match("brow", &candidates);
        assert_eq!(idx.first(), Some(&1), "browser.md ranks first");
    }

    #[test]
    fn fuzzy_path_segment_matches_beat_infix_matches() {
        let candidates = vec![
            "src/emi/main.md".to_string(),
            "sourced/reminders/main.md".to_string(),
        ];
        // "em" matches at a slash boundary in the first candidate and wins,
        // even though both are subsequence matches.
        let idx = fuzzy_match("em", &candidates);
        assert_eq!(idx.first(), Some(&0));
    }

    #[test]
    fn search_tree_reports_file_line_and_text() {
        let root = scratch_tree(&["a.md", "sub/b.md"]);
        std::fs::write(root.join("a.md"), "hello\nworld\nHELLO again\n").expect("write a");
        std::fs::write(root.join("sub/b.md"), "nothing\nhello there\n").expect("write b");
        let hits = search_tree(&root, "hello", 100);
        let rel: Vec<(String, usize, String)> = hits
            .iter()
            .map(|h| {
                (
                    h.path.strip_prefix(&root).unwrap().display().to_string(),
                    h.line,
                    h.text.clone(),
                )
            })
            .collect();
        assert_eq!(
            rel,
            vec![
                ("a.md".to_string(), 1, "hello".to_string()),
                ("a.md".to_string(), 3, "HELLO again".to_string()),
                ("sub/b.md".to_string(), 2, "hello there".to_string()),
            ],
            "case-insensitive, file order then line order"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn search_tree_respects_the_hit_cap_and_skips_empty_queries() {
        let root = scratch_tree(&["a.md"]);
        std::fs::write(root.join("a.md"), "x\nx\nx\nx\nx\n").expect("write");
        assert_eq!(search_tree(&root, "x", 2).len(), 2);
        assert!(search_tree(&root, "", 100).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }
}

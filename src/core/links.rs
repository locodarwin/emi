//! Resolving a link target found in a document into something followable.
//!
//! A target comes from CommonMark (`[text](docs/a.md)`), an autolink
//! (`<https://…>`), or a wikilink (`[[Note Name]]`, `[[path/Note|display]]`).
//! Resolution is deliberately conservative:
//!
//! * anything with a URL scheme is external (never opened, copied instead),
//! * a target with a path separator or a markdown extension is a relative
//!   path from the current file's directory,
//! * a bare name is a wikilink: it resolves to a sibling `.md`, else to the
//!   first markdown file in the tree whose stem matches (case-insensitive),
//! * a target that resolves nowhere is offered for creation.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::core::files;

/// What a link target turned out to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// An external URL (http, https, mailto, ...): copy it, never open it.
    External(String),
    /// A file that exists on disk.
    Existing(PathBuf),
    /// A file that does not exist yet; following it offers to create it.
    Missing(PathBuf),
    /// An in-document anchor (`#section`) or an empty target: nothing to do.
    Anchor,
}

/// Does `target` carry a URL scheme (`https:`, `mailto:`, `obsidian:`, ...)?
fn has_scheme(target: &str) -> bool {
    let Some(colon) = target.find(':') else {
        return false;
    };
    let scheme = &target[..colon];
    !scheme.is_empty()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
}

/// Whether a target is an external URL (for display and for copying rather
/// than following).
pub fn is_external(target: &str) -> bool {
    has_scheme(target.trim())
}

fn has_markdown_extension(segment: &str) -> bool {
    let Some(dot) = segment.rfind('.') else {
        return false;
    };
    matches!(&segment[dot + 1..], "md" | "markdown")
}

/// Resolve `target` against the tree rooted at `root`, as linked from
/// `current_file`.
pub fn resolve(current_file: &Path, root: &Path, target: &str) -> Resolution {
    resolve_in(&Tree::new(root), current_file, target)
}

/// The markdown files under a root, scanned once and asked many times.
///
/// A bare name that is not a sibling falls back to a tree-wide match on the
/// file stem, and finding that means walking the tree. Done per link, as it
/// was, the broken-link pass walked the tree once for every missing wikilink
/// on every keystroke: a thousand-link note in a three-hundred-file tree
/// cost two hundred milliseconds a character. The walk is now lazy and
/// shared across every link resolved against the same tree, and a tree that
/// never needs it never does it.
pub struct Tree<'a> {
    root: &'a Path,
    stems: std::cell::OnceCell<HashMap<String, PathBuf>>,
}

impl<'a> Tree<'a> {
    pub fn new(root: &'a Path) -> Self {
        Tree {
            root,
            stems: std::cell::OnceCell::new(),
        }
    }

    /// The first file in scan order whose stem is `stem`, ignoring case -
    /// the same answer the per-link walk gave.
    fn by_stem(&self, stem: &str) -> Option<PathBuf> {
        self.stems
            .get_or_init(|| {
                let mut stems = HashMap::new();
                for path in files::scan_markdown(self.root) {
                    let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    stems.entry(name.to_ascii_lowercase()).or_insert(path);
                }
                stems
            })
            .get(&stem.to_ascii_lowercase())
            .cloned()
    }
}

/// [`resolve`], against a tree whose scan is shared.
pub fn resolve_in(tree: &Tree, current_file: &Path, target: &str) -> Resolution {
    let root = tree.root;
    let target = target.trim();
    if target.is_empty() {
        return Resolution::Anchor;
    }
    if target.starts_with('#') {
        return Resolution::Anchor;
    }
    if has_scheme(target) {
        return Resolution::External(target.to_string());
    }

    // Drop any `#anchor` fragment, keeping the path part.
    let path_part = target.split('#').next().unwrap_or("").trim();
    if path_part.is_empty() {
        return Resolution::Anchor;
    }

    // `Path::new("notes.md").parent()` is `Some("")` rather than `None`, so
    // the fallback to the tree root needs asking for: without it a file
    // opened by a bare name resolves its links against whatever directory
    // emi happens to have been started in.
    let current_dir = current_file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| root.to_path_buf());

    let looks_like_path = path_part.contains('/') || has_markdown_extension(path_part);

    if looks_like_path {
        let candidate = current_dir.join(path_part);
        // A file that is there is the answer, whatever its extension. Only
        // when nothing is there does emi guess at `.md`.
        if candidate.is_file() {
            return Resolution::Existing(candidate);
        }
        let candidate = if candidate.extension().is_some() {
            candidate
        } else {
            candidate.with_extension("md")
        };
        return if candidate.exists() {
            Resolution::Existing(candidate)
        } else {
            // Absolute-ish paths keep their shape; relative ones are created
            // next to the current file.
            Resolution::Missing(candidate)
        };
    }

    // The exact name next to this file, if that is a file: `[LICENSE](LICENSE)`
    // and `[Cargo.toml](Cargo.toml)` are the links a project's README is made
    // of, and emi called both of them broken and offered to create
    // `LICENSE.md` beside the `LICENSE` that was already there. A directory
    // of the same name is not an answer, because emi cannot open one as a
    // buffer.
    let literal = current_dir.join(path_part);
    if literal.is_file() {
        return Resolution::Existing(literal);
    }

    // A bare name: sibling `.md` first, then a tree-wide stem match.
    let sibling = current_dir.join(format!("{path_part}.md"));
    if sibling.exists() {
        return Resolution::Existing(sibling);
    }
    if let Some(found) = tree.by_stem(path_part) {
        return Resolution::Existing(found);
    }
    Resolution::Missing(sibling)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_tree(spec: &[&str]) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("emi-links-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create root");
        for item in spec {
            let path = root.join(item);
            if item.ends_with('/') {
                std::fs::create_dir_all(&path).expect("dir");
            } else {
                std::fs::create_dir_all(path.parent().expect("parent")).expect("parent");
                std::fs::write(&path, "# x\n").expect("file");
            }
        }
        root
    }

    #[test]
    fn a_file_that_exists_resolves_whatever_its_extension() {
        // The links a project's README is made of. emi called both of these
        // broken and offered to create `LICENSE.md` beside the `LICENSE`
        // that was already there.
        let root = temp_tree(&["LICENSE", "Cargo.toml", "docs/Makefile", "notes.md"]);
        let here = root.join("notes.md");
        for target in ["LICENSE", "Cargo.toml", "docs/Makefile"] {
            assert_eq!(
                resolve(&here, &root, target),
                Resolution::Existing(root.join(target)),
                "{target}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_directory_of_the_right_name_is_not_a_file_to_open() {
        // emi cannot open a directory as a buffer, so a bare name still
        // means the markdown file, not the folder beside it.
        let root = temp_tree(&["notes/", "notes.md", "here.md"]);
        assert_eq!(
            resolve(&root.join("here.md"), &root, "notes"),
            Resolution::Existing(root.join("notes.md"))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn external_targets_are_never_files() {
        let root = temp_tree(&["a.md"]);
        let a = root.join("a.md");
        assert_eq!(
            resolve(&a, &root, "https://example.com"),
            Resolution::External("https://example.com".to_string())
        );
        assert_eq!(
            resolve(&a, &root, "mailto:x@y.z"),
            Resolution::External("mailto:x@y.z".to_string())
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn anchors_and_empty_targets_do_nothing() {
        let root = temp_tree(&["a.md"]);
        let a = root.join("a.md");
        assert_eq!(resolve(&a, &root, "#section"), Resolution::Anchor);
        assert_eq!(resolve(&a, &root, "   "), Resolution::Anchor);
        assert_eq!(resolve(&a, &root, "a.md#frag"), Resolution::Existing(a));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn relative_paths_resolve_and_missing_ones_are_creatable() {
        let root = temp_tree(&["notes/a.md", "notes/b.md"]);
        let a = root.join("notes/a.md");
        assert_eq!(
            resolve(&a, &root, "b.md"),
            Resolution::Existing(root.join("notes/b.md"))
        );
        assert_eq!(
            resolve(&a, &root, "sub/missing.md"),
            Resolution::Missing(root.join("notes/sub/missing.md"))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn wikilinks_find_a_stem_anywhere_in_the_tree() {
        let root = temp_tree(&["notes/a.md", "other/Deep Note.md"]);
        let a = root.join("notes/a.md");
        assert_eq!(
            resolve(&a, &root, "Deep Note"),
            Resolution::Existing(root.join("other/Deep Note.md")),
            "case-insensitive stem match across the tree"
        );
        // A sibling wins over a tree-wide match.
        let sibling = root.join("notes/Twin.md");
        std::fs::write(&sibling, "# twin\n").expect("write");
        assert_eq!(resolve(&a, &root, "Twin"), Resolution::Existing(sibling));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn bare_missing_names_resolve_next_to_the_current_file() {
        let root = temp_tree(&["notes/a.md"]);
        let a = root.join("notes/a.md");
        assert_eq!(
            resolve(&a, &root, "Brand New"),
            Resolution::Missing(root.join("notes/Brand New.md"))
        );
        let _ = std::fs::remove_dir_all(root);
    }
}

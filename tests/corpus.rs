//! Run every pure stage of emi over a directory of real markdown files.
//!
//! The goldens pin down what a handful of fixtures look like; this test asks
//! a different question of a much larger pile of documents nobody wrote for
//! emi: does any of them make a stage panic, or break an invariant the rest of
//! the program leans on? It is ignored by default because it needs a corpus.
//! Point `EMI_CORPUS` at a directory and run
//!
//! ```text
//! EMI_CORPUS=~/some/docs cargo test --release --test corpus -- --ignored --nocapture
//! ```
//!
//! Every file is parsed, laid out at several widths with wrap on and off,
//! painted at a few scroll positions, scanned for statistics,
//! searched, exported to HTML, and opened as editor source. A failure names
//! the file and the stage, and the test keeps going so one run lists them all.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Instant;

use emi::core::config::ThemeName;
use emi::core::edit::Cursor;
use emi::core::export;
use emi::core::layout::{ImagePlan, Layout};
use emi::core::lists;
use emi::core::live::Live;
use emi::core::md::{Embeds, render_in};
use emi::core::model::Role;
use emi::core::search::Pattern;
use emi::core::search::find_in_lines;
use emi::core::stats;
use emi::ui::{Theme, export_css, paint};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;

const WIDTHS: &[usize] = &[24, 40, 80, 132];
const TAB_WIDTH: usize = 4;

/// Markdown files under `dir`, skipping build output and vendored trees.
fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if name == "target" || name == "node_modules" || name.starts_with('.') {
                continue;
            }
            collect(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
}

/// Run `stage` and turn a panic into a message naming it.
fn stage<T>(name: &str, run: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(run)).map_err(|payload| {
        let message = payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_else(|| "panic".into());
        format!("{name}: {message}")
    })
}

/// Everything emi does to one file that does not need a terminal.
///
/// Returns the problems found, each a one-line description; an empty list is
/// a clean file.
fn exercise(path: &Path, text: &str, root: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let embeds = Embeds {
        current: path.to_path_buf(),
        root: root.to_path_buf(),
    };
    let doc = match stage("render", || render_in(text, Some(embeds))) {
        Ok(doc) => doc,
        Err(e) => return vec![e],
    };

    // The rendered rows carry the source back: a row claims a line that
    // exists, and a code token never crosses a line.
    for (index, row) in doc.rows.iter().enumerate() {
        if row.source_line == 0 || row.source_line > doc.total_source_lines.max(1) {
            problems.push(format!(
                "render: row {index} claims source line {} of {}",
                row.source_line, doc.total_source_lines
            ));
            break;
        }
        if row.spans.iter().any(|span| span.text.contains('\n')) {
            problems.push(format!("render: row {index} holds a newline"));
            break;
        }
    }

    let theme = Theme::default();
    for &width in WIDTHS {
        for wrap in [true, false] {
            let layout = match stage(&format!("layout w={width} wrap={wrap}"), || {
                Layout::build(&doc, width, wrap, false, TAB_WIDTH)
            }) {
                Ok(layout) => layout,
                Err(e) => {
                    problems.push(e);
                    continue;
                }
            };
            if layout.rows.len() < doc.rows.len() {
                problems.push(format!(
                    "layout w={width} wrap={wrap}: {} display rows for {} logical rows",
                    layout.rows.len(),
                    doc.rows.len()
                ));
            }
            if wrap {
                // A wrapped row fits unless it is one unbreakable word, and
                // then it is exactly that word; anything wider is a bug.
                for (index, row) in layout.rows.iter().enumerate() {
                    if row.fixed {
                        continue;
                    }
                    let shown: usize = row
                        .spans
                        .iter()
                        .map(|span| UnicodeWidthStr::width(span.text.as_str()))
                        .sum();
                    let text: String = row.spans.iter().map(|span| span.text.as_str()).collect();
                    let longest_word = text
                        .split_whitespace()
                        .map(UnicodeWidthStr::width)
                        .max()
                        .unwrap_or(0);
                    if shown > width && longest_word < shown {
                        problems.push(format!(
                            "layout w={width}: wrapped row {index} is {shown} wide: {text:?}"
                        ));
                        break;
                    }
                }
            }
            let height = 24u16;
            let last = layout.rows.len().saturating_sub(1);
            for scroll in [0, last / 2, last] {
                for x_scroll in [0, 3, 40] {
                    if x_scroll > 0 && wrap {
                        continue;
                    }
                    let name =
                        format!("paint w={width} wrap={wrap} scroll={scroll} pan={x_scroll}");
                    if let Err(e) = stage(&name, || {
                        let backend = TestBackend::new(width as u16, height);
                        let mut terminal = Terminal::new(backend).expect("terminal");
                        let mut roles = vec![vec![Role::Plain; width]; height as usize];
                        terminal
                            .draw(|frame| {
                                let area = Rect::new(0, 0, width as u16, height);
                                paint(
                                    &layout,
                                    &theme,
                                    area,
                                    scroll,
                                    x_scroll,
                                    Pattern::new("the").as_ref(),
                                    frame.buffer_mut(),
                                    Some(&mut roles),
                                );
                            })
                            .expect("draw");
                    }) {
                        problems.push(e);
                    }
                }
            }
        }
    }

    if let Err(e) = stage("stats", || stats::compute(text)) {
        problems.push(e);
    }
    // A picture plan that knows every image the document names, so the
    // reservation path runs on every file that has one.
    if !doc.images.is_empty() {
        let plan = ImagePlan {
            cell: (10, 20),
            max_rows: 12,
            sizes: doc
                .images
                .iter()
                .map(|image| (image.target.clone(), (640, 480)))
                .collect(),
        };
        if let Err(e) = stage("layout with images", || {
            Layout::build_with_images(&doc, 80, true, false, TAB_WIDTH, Some(&plan))
        }) {
            problems.push(e);
        }
    }
    if let Err(e) = stage("search", || find_in_lines("the", &doc.source_lines)) {
        problems.push(e);
    }
    if let Err(e) = stage("export", || {
        export::html(text, "corpus", &export_css(ThemeName::Default), None)
    }) {
        problems.push(e);
    }
    // The editor, with the cursor on each of a few hundred lines in turn: every
    // line keeps a row, and what is drawn at the cursor's cell is where it is.
    // Every picture is there and some size.
    let count = text.split('\n').count();
    let sizes = doc
        .images
        .iter()
        .map(|image| (image.target.clone(), (300, 200)));
    let plan = ImagePlan {
        cell: (10, 20),
        max_rows: 12,
        sizes: sizes.collect(),
    };
    for wrap in [true, false] {
        if let Err(e) = stage("editor", || {
            let mut live = Live::build(&doc, text, 80, wrap, TAB_WIDTH, 0, Some(&plan));
            for line in (0..count).step_by(count / 300 + 1) {
                live.activate(line);
                assert!(live.row_count() >= count);
                let row = live.first_row(line);
                assert_eq!(live.locate(row), Some((line, 0)));
                assert_eq!(live.cell_of(Cursor::new(line, 0)), (row, 0));
                assert_eq!(live.place_at(row, 0), Cursor::new(line, 0));
                for near in row.saturating_sub(3)..row + 3 {
                    for column in [0, 7, 40, 79] {
                        let place = live.place_at(near, column);
                        assert_eq!(place, place.clamp(text), "row {near} column {column}");
                    }
                    let to = Cursor::new(line + 1, 3);
                    live.selected(near, Cursor::new(line.saturating_sub(1), 2), to);
                }
            }
        }) {
            problems.push(e);
        }
    }
    // `Enter` at the end of a line, in and out of lists: nothing above the
    // line changes, and nothing after it but the space at the break.
    if let Err(e) = stage("enter", || {
        for (line, typed) in text.split('\n').enumerate().step_by(count / 100 + 1) {
            let end = Cursor::new(line, typed.trim_end_matches('\r').chars().count());
            let Some((after, cursor)) = lists::enter(text, end) else {
                continue;
            };
            let from = Cursor::new(line, 0).byte_offset(text);
            assert!(after.starts_with(&text[..from]), "line {line}");
            assert!(after.ends_with(&text[from + typed.len()..]), "line {line}");
            assert_eq!(cursor, cursor.clamp(&after), "line {line}");
        }
    }) {
        problems.push(e);
    }
    problems
}

#[test]
#[ignore = "needs EMI_CORPUS pointing at a directory of markdown files"]
fn every_file_in_the_corpus_survives_every_stage() {
    let Ok(dir) = std::env::var("EMI_CORPUS") else {
        eprintln!("EMI_CORPUS is not set; nothing to do");
        return;
    };
    let root = PathBuf::from(dir);
    let mut files = Vec::new();
    collect(&root, &mut files);
    files.sort();
    eprintln!("{} files under {}", files.len(), root.display());

    let mut failures = Vec::new();
    let mut slowest: Vec<(u128, PathBuf)> = Vec::new();
    let mut bytes = 0usize;
    for path in &files {
        let Ok(text) = fs::read_to_string(path) else {
            continue; // Not UTF-8, which emi refuses at open anyway.
        };
        bytes += text.len();
        let started = Instant::now();
        let problems = exercise(path, &text, &root);
        let elapsed = started.elapsed().as_millis();
        slowest.push((elapsed, path.clone()));
        for problem in problems {
            eprintln!("{}: {problem}", path.display());
            failures.push((path.clone(), problem));
        }
    }
    slowest.sort_by_key(|(ms, _)| std::cmp::Reverse(*ms));
    eprintln!("{} files, {} bytes; slowest:", files.len(), bytes);
    for (ms, path) in slowest.iter().take(8) {
        eprintln!("  {ms:>6} ms  {}", path.display());
    }
    assert!(
        failures.is_empty(),
        "{} problems in {} files",
        failures.len(),
        failures
            .iter()
            .map(|(path, _)| path)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    );
}

//! Golden-screen tests for the renderer, layout, panels and overlays.
//!
//! Each fixture is rendered at a set of terminal sizes (three regular and one
//! narrow) and compared against a stored snapshot under tests/golden. A
//! snapshot records the screen text and, per cell, a single character code for
//! the semantic role, so style drift shows up as a diff too.
//!
//! Regenerate snapshots with `EMI_UPDATE_GOLDEN=1 cargo test`, then eyeball the
//! diff before committing.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use emi::app::help_pages;
use emi::core::color::Depth;
use emi::core::config::ThemeName;
use emi::core::diag;
use emi::core::edit::{Cursor, display_column, line_at, selection_columns, source_doc};
use emi::core::layout::{ImagePlan, Layout};
use emi::core::md::{Embeds, render, render_in};
use emi::core::model::Role;
use emi::core::search::Pattern;
use emi::core::stats;
use emi::ui::{
    EditStatus, Theme, help_box, paint, paint_border, paint_browser, paint_cursor,
    paint_diagnostics, paint_help, paint_list_overlay, paint_outline, paint_picker, paint_prompt,
    paint_selection, paint_stats, paint_status, paint_status_edit, paint_tabs,
};
use emi::window::{Direction, Window};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

const FIXTURES: &[&str] = &[
    "headings",
    "emphasis",
    "lists",
    "code",
    "quotes",
    "inline",
    "gfm",
    "table",
    "frontmatter",
    "callouts",
    "math",
    "footnotes",
    "syntax",
    "wide",
];

/// The tab width the editor goldens render at; matches the config default.
const DEFAULT_TAB_WIDTH: usize = 4;

/// Three regular sizes plus a narrow one.
const SIZES: &[(u16, u16)] = &[(80, 30), (60, 20), (40, 12), (24, 10)];

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(format!("{name}.md"))
}

fn read_fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_path(name)).expect("fixture readable")
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
}

fn role_code(role: Role) -> char {
    match role {
        Role::Plain => '.',
        Role::Heading(1) => '1',
        Role::Heading(2) => '2',
        Role::Heading(3) => '3',
        Role::Heading(4) => '4',
        Role::Heading(5) => '5',
        Role::Heading(6) => '6',
        Role::Heading(_) => '?',
        Role::Emphasis => 'e',
        Role::Strong => 's',
        Role::InlineCode => 'c',
        Role::CodeBlock => 'C',
        Role::BlockQuote => 'q',
        // Callouts share a code per purpose rather than per kind: the screen
        // block records which kind it is in the title text, and five more
        // letters each would make the attribute map harder to read than the
        // thing it documents.
        Role::Callout(_) => 'u',
        Role::CalloutTitle(_) => 'U',
        // `$` for its own delimiter. `m` was already frontmatter's.
        Role::Embed => 'E',
        Role::Footnote => 'F',
        Role::FootnoteDef => 'N',
        Role::Math => '$',
        // The code token roles, each by a character its own syntax uses:
        // `k` for a keyword, the quote, the comment slash, a digit for a
        // number, the preprocessor's hash for a directive.
        Role::CodeKeyword => 'k',
        Role::CodeString => '"',
        Role::CodeComment => '/',
        Role::CodeNumber => '0',
        Role::CodeMeta => '#',
        Role::ListBullet => 'b',
        Role::ListNumber => 'n',
        Role::Link => 'l',
        Role::ImagePlaceholder => 'i',
        Role::ThematicBreak => '-',
        Role::Strikethrough => 'x',
        Role::TaskList => 't',
        Role::Frontmatter => 'm',
        Role::Table => 'T',
        Role::TableHeader => 'H',
        Role::Match => 'M',
        Role::Prompt => 'P',
        Role::OutlineItem => 'o',
        Role::OutlineActive => 'O',
        Role::Diagnostic => 'd',
        Role::StatusLine => 'S',
        // `|` for the column it draws.
        Role::Border => '|',
        Role::Tab => 'a',
        Role::TabActive => 'A',
        Role::Picker => 'p',
        Role::PickerActive => 'Q',
        Role::BrowserDir => 'D',
        Role::BrowserFile => 'f',
        Role::BrowserActive => 'B',
        Role::BrowserTitle => 'W',
        Role::LinkItem => 'k',
        Role::LinkActive => 'K',
        Role::LinkTitle => 'Y',
        Role::Cursor => '@',
        Role::Selection => 'V',
    }
}

/// Run `draw` against a fresh `w`x`h` buffer, then serialize the screen text
/// and the per-cell role codes.
fn capture_with<F>(w: u16, h: u16, draw: F) -> (Vec<String>, Vec<String>)
where
    F: FnOnce(&mut Buffer, &mut Vec<Vec<Role>>),
{
    let backend = TestBackend::new(w, h);
    let mut terminal = Terminal::new(backend).expect("terminal from test backend");
    let mut roles: Vec<Vec<Role>> = vec![vec![Role::Plain; w as usize]; h as usize];
    let snapshot: RefCell<Option<Buffer>> = RefCell::new(None);

    terminal
        .draw(|frame| {
            draw(frame.buffer_mut(), &mut roles);
            *snapshot.borrow_mut() = Some(frame.buffer_mut().clone());
        })
        .expect("draw");

    let buf = snapshot.borrow();
    let buf = buf.as_ref().expect("snapshot captured");
    let mut screen = Vec::with_capacity(h as usize);
    let mut attr = Vec::with_capacity(h as usize);
    for y in 0..h as usize {
        let mut line = String::with_capacity(w as usize);
        let mut codes = String::with_capacity(w as usize);
        for x in 0..w as usize {
            line.push_str(buf[(x as u16, y as u16)].symbol());
            codes.push(role_code(roles[y][x]));
        }
        screen.push(line);
        attr.push(codes);
    }
    (screen, attr)
}

/// Capture the document view for `md` at the given viewport.
#[allow(clippy::too_many_arguments)]
fn capture_document(
    md: &str,
    w: u16,
    h: u16,
    scroll: usize,
    x_scroll: usize,
    wrap: bool,
    query: Option<&str>,
) -> (Vec<String>, Vec<String>) {
    let doc = render(md);
    let layout = Layout::build(&doc, w as usize, wrap, false, DEFAULT_TAB_WIDTH);
    let theme = Theme::default();
    let area = Rect::new(0, 0, w, h);
    let pattern = query.and_then(Pattern::new);
    capture_with(w, h, |buf, roles| {
        paint(
            &layout,
            &theme,
            area,
            scroll,
            x_scroll,
            pattern.as_ref(),
            buf,
            Some(roles),
        );
    })
}

fn golden_text(w: u16, h: u16, scroll: usize, screen: &[String], attr: &[String]) -> String {
    let mut out = String::new();
    if scroll == 0 {
        out.push_str(&format!("SIZE={w}x{h}\n"));
    } else {
        out.push_str(&format!("SIZE={w}x{h}\nSCROLL={scroll}\n"));
    }
    out.push_str("SCREEN:\n");
    for line in screen {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("ATTRS:\n");
    for line in attr {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Write (or compare) a snapshot under a logical key plus size.
fn emit(key: &str, w: u16, h: u16, scroll: usize, screen: &[String], attr: &[String]) {
    let file = if scroll == 0 {
        format!("{key}.{w}x{h}.golden")
    } else {
        format!("{key}.{w}x{h}.s{scroll}.golden")
    };
    let path = golden_dir().join(file);
    let expected = golden_text(w, h, scroll, screen, attr);

    if std::env::var_os("EMI_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, expected).expect("write golden");
        return;
    }

    let actual = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} (run with EMI_UPDATE_GOLDEN=1 to generate)",
            path.display()
        )
    });
    assert_eq!(
        actual.trim_end_matches('\n'),
        expected.trim_end_matches('\n'),
        "golden mismatch for {key} at {w}x{h} scroll {scroll}"
    );
}

#[allow(clippy::too_many_arguments)]
fn check_document(
    key: &str,
    md: &str,
    w: u16,
    h: u16,
    scroll: usize,
    x_scroll: usize,
    wrap: bool,
    query: Option<&str>,
) {
    let (screen, attr) = capture_document(md, w, h, scroll, x_scroll, wrap, query);
    emit(key, w, h, scroll, &screen, &attr);
}

#[test]
fn golden_at_all_sizes() {
    for fixture in FIXTURES {
        let md = read_fixture(fixture);
        for &(w, h) in SIZES {
            check_document(fixture, &md, w, h, 0, 0, true, None);
        }
    }
}

/// Embeds need a file on disk to resolve against, so this fixture goes
/// through `render_in` rather than the `FIXTURES` loop, which renders a bare
/// string. The host and the note are siblings in the fixtures directory, so
/// the bare name resolves to the sibling and never reaches a tree scan.
#[test]
fn golden_embeds() {
    let md = read_fixture("embed-host");
    let embeds = Embeds {
        current: fixture_path("embed-host"),
        root: fixture_path("embed-host")
            .parent()
            .expect("fixtures directory")
            .to_path_buf(),
    };
    let doc = render_in(&md, Some(embeds));
    let theme = Theme::default();
    for &(w, h) in SIZES {
        let layout = Layout::build(&doc, w as usize, true, false, DEFAULT_TAB_WIDTH);
        let area = Rect::new(0, 0, w, h);
        let (screen, attr) = capture_with(w, h, |buf, roles| {
            paint(&layout, &theme, area, 0, 0, None, buf, Some(roles));
        });
        emit("embeds", w, h, 0, &screen, &attr);
    }
}

/// Pictures reserve rows under their placeholders when the layout is given a
/// plan: the terminal's cell size and each picture's pixel size. The golden
/// cannot hold the picture, which the terminal draws; it holds the rows the
/// layout cleared for it, which is what every row below the picture is
/// placed relative to.
#[test]
fn golden_image_reservations() {
    let md = read_fixture("images");
    let doc = render(&md);
    let theme = Theme::default();
    let plan = ImagePlan {
        cell: (10, 20),
        max_rows: 6,
        sizes: [("cat.png", (400, 300)), ("inline.png", (50, 50))]
            .into_iter()
            .map(|(target, size)| (target.to_string(), size))
            .collect(),
    };
    for &(w, h) in &[(60u16, 20u16), (40, 12)] {
        let layout = Layout::build_with_images(
            &doc,
            w as usize,
            true,
            false,
            DEFAULT_TAB_WIDTH,
            Some(&plan),
        );
        assert_eq!(layout.images.len(), 2, "two pictures the plan knows");
        let area = Rect::new(0, 0, w, h);
        let (screen, attr) = capture_with(w, h, |buf, roles| {
            paint(&layout, &theme, area, 0, 0, None, buf, Some(roles));
        });
        emit("images", w, h, 0, &screen, &attr);
    }
}

/// The highlighting fixture holds six languages and does not fit on a
/// reading screen, so the four sizes above only ever cover the first two.
/// This one is tall enough to hold the whole file, which is what makes the
/// nested markdown fence and the unknown-language block part of a golden.
#[test]
fn golden_syntax_whole_file() {
    let md = read_fixture("syntax");
    check_document("syntax-whole", &md, 80, 124, 0, 0, true, None);
}

#[test]
fn golden_scrolled_viewport() {
    check_document("code", &read_fixture("code"), 60, 20, 3, 0, true, None);
    check_document(
        "headings",
        &read_fixture("headings"),
        80,
        30,
        7,
        0,
        true,
        None,
    );
}

#[test]
fn golden_wrap_disabled_at_narrow_width() {
    // With wrap off, overflowing rows keep their full text and rely on
    // horizontal scroll, exactly like milestone 1.
    check_document(
        "inline.nowrap",
        &read_fixture("inline"),
        24,
        10,
        0,
        0,
        false,
        None,
    );
    check_document(
        "gfm.nowrap",
        &read_fixture("gfm"),
        40,
        12,
        0,
        0,
        false,
        None,
    );
    // And panned: with wrap off every row pans, prose included, so the tail
    // of a long paragraph is reachable. It was not, until the layout started
    // marking unwrapped rows as fixed.
    check_document(
        "inline.nowrap.xscroll",
        &read_fixture("inline"),
        24,
        10,
        0,
        12,
        false,
        None,
    );
}

#[test]
fn golden_horizontal_scroll_of_fixed_rows() {
    check_document(
        "table.xscroll",
        &read_fixture("table"),
        40,
        12,
        0,
        10,
        true,
        None,
    );
    check_document(
        "code.xscroll",
        &read_fixture("code"),
        40,
        12,
        0,
        6,
        true,
        None,
    );
}

#[test]
fn golden_in_file_search_highlight() {
    check_document(
        "inline.search",
        &read_fixture("inline"),
        60,
        20,
        0,
        0,
        true,
        Some("strikethrough"),
    );
    check_document(
        "gfm.search-task",
        &read_fixture("gfm"),
        60,
        20,
        0,
        0,
        true,
        Some("task"),
    );
}

/// Lines long enough that anything left unpainted behind an overlay shows.
const LONG_DOCUMENT: &str = "# Heading\n\nXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX one\n\nXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX two\n\nXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX three\n\nXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX four\n";

/// Every overlay, painted the way the event loop paints it: over a document
/// pane that has already been drawn in the same frame.
///
/// The overlay goldens before these drew onto an empty buffer, so an overlay
/// that wrote only its own characters looked correct in the test and showed
/// the document through every short line in the running program.
#[test]
fn golden_overlays_cover_the_document_under_them() {
    let doc = render(LONG_DOCUMENT);
    let theme = Theme::default();
    let (w, h) = (60u16, 10u16);
    let layout = Layout::build(&doc, w as usize, true, false, DEFAULT_TAB_WIDTH);
    let area = Rect::new(0, 0, w, h);

    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint(&layout, &theme, area, 0, 0, None, buf, Some(roles));
        paint_stats(
            &theme,
            area,
            &stats::compute(LONG_DOCUMENT),
            "long.md",
            buf,
            Some(roles),
        );
    });
    emit("overlay.stats-over-document", w, h, 0, &screen, &attr);

    // Two problems, so the overlay has two rows to cover the document with.
    // The table has to sit outside the fence to be a table at all.
    let problems = "| a | b |\n|---|---|\n| x | y | extra |\n\n```rust\nfn main() {}\n";
    let with_problems = format!("{problems}\n{LONG_DOCUMENT}");
    let pdoc = render(&with_problems);
    let players = Layout::build(&pdoc, w as usize, true, false, DEFAULT_TAB_WIDTH);
    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint(&players, &theme, area, 0, 0, None, buf, Some(roles));
        paint_diagnostics(
            &theme,
            area,
            &diag::scan(&with_problems),
            0,
            None,
            buf,
            Some(roles),
        );
    });
    emit("overlay.diagnostics-over-document", w, h, 0, &screen, &attr);

    // The search bar takes the pane's last content row, which the document
    // has already filled. The `/` is the caller's, the way the app passes it.
    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint(&layout, &theme, area, 0, 0, None, buf, Some(roles));
        paint_prompt(
            &theme,
            Rect::new(0, h - 1, w, 1),
            "/one  (1/1)",
            buf,
            Some(roles),
        );
    });
    emit("overlay.prompt-over-document", w, h, 0, &screen, &attr);
}

#[test]
fn golden_outline_panel() {
    let md = read_fixture("headings");
    let doc = render(&md);
    let theme = Theme::default();
    let (w, h) = (80u16, 24u16);
    let layout = Layout::build(&doc, 52, true, false, DEFAULT_TAB_WIDTH);
    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint_outline(
            &theme,
            Rect::new(0, 0, 28, h),
            &doc.headings,
            2,
            "Outline",
            buf,
            Some(roles),
        );
        paint(
            &layout,
            &theme,
            Rect::new(28, 0, w - 28, h),
            0,
            0,
            None,
            buf,
            Some(roles),
        );
    });
    emit("outline.open", w, h, 0, &screen, &attr);
}

#[test]
fn golden_reading_stats_overlay() {
    let md = read_fixture("headings");
    let stats = stats::compute(&md);
    let theme = Theme::default();
    let (w, h) = (52u16, 8u16);
    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint_stats(
            &theme,
            Rect::new(0, 0, w, h),
            &stats,
            "headings.md",
            buf,
            Some(roles),
        );
    });
    emit("stats.overlay", w, h, 0, &screen, &attr);
}

#[test]
fn golden_help_window() {
    // A box centered on the whole screen over the document, not a panel in
    // a pane, with a tab strip and two columns. The first page at 80x24,
    // where it fits; the Commands page at 60x16, scrolled, where it does
    // not and the rows are cut at the border; the Editing page at 100x40.
    // The document is painted first so the golden shows the box covering
    // it.
    let md = read_fixture("headings");
    let theme = Theme::default();
    let pages = help_pages();
    for (key, w, h, page, scroll) in [
        ("help", 80u16, 24u16, 0usize, 0usize),
        ("help.commands", 60, 16, 3, 5),
        ("help.editing", 100, 40, 2, 0),
    ] {
        let (screen, attr) = capture_with(w, h, |buf, roles| {
            let doc = render(&md);
            let layout = Layout::build(&doc, w as usize, true, false, DEFAULT_TAB_WIDTH);
            paint(
                &layout,
                &theme,
                Rect::new(0, 0, w, h),
                0,
                0,
                None,
                buf,
                Some(roles),
            );
            let screen = Rect::new(0, 0, w, h);
            paint_help(
                &theme,
                help_box(screen, &pages),
                &pages,
                page,
                scroll,
                buf,
                Some(roles),
            );
        });
        emit(key, w, h, scroll, &screen, &attr);
    }
}

#[test]
fn golden_diagnostics_overlay() {
    // Two real problems, in document order: a table whose body row has a
    // cell too many, and a fence that never closes. The table used to sit
    // *inside* the unclosed fence, where it is a picture of a table and no
    // longer reported at all.
    let md = "| a | b |\n|---|---|\n| x | y | extra |\n\n```rust\nfn main() {}\n";
    let diagnostics = diag::scan(md);
    let theme = Theme::default();
    let (w, h) = (60u16, 6u16);
    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint_diagnostics(
            &theme,
            Rect::new(0, 0, w, h),
            &diagnostics,
            1,
            None,
            buf,
            Some(roles),
        );
    });
    emit("diag.overlay", w, h, 0, &screen, &attr);
}

#[test]
fn golden_tab_bar() {
    let theme = Theme::default();
    let names = vec![
        "emi.md".to_string(),
        "README.md".to_string(),
        "long-name-notes.md".to_string(),
    ];
    for &(w, h) in &[(80u16, 3u16), (24u16, 3u16)] {
        let (screen, attr) = capture_with(w, h, |buf, roles| {
            paint_tabs(&theme, Rect::new(0, 0, w, 1), &names, 1, buf, Some(roles));
        });
        emit("tabbar.multi", w, h, 0, &screen, &attr);
    }
}

/// Capture the editor pane for `source` at the given viewport: raw source
/// rows, the cursor, and the editor status line.
#[allow(clippy::too_many_arguments)]
fn capture_editor(
    path: &Path,
    source: &str,
    w: u16,
    h: u16,
    cursor: (usize, usize),
    scroll: usize,
    x_scroll: usize,
    mode: &str,
    modified: bool,
) -> (Vec<String>, Vec<String>) {
    // Source rows are fixed and never soft-wrap, so the pane width is the only
    // thing the layout needs.
    let layout = Layout::build(
        &source_doc(source, DEFAULT_TAB_WIDTH),
        w as usize,
        false,
        false,
        DEFAULT_TAB_WIDTH,
    );
    let theme = Theme::default();
    let content_h = h.saturating_sub(1);
    let content = Rect::new(0, 0, w, content_h);
    let (line, col) = cursor;
    let total_lines = source.split('\n').count();
    let line_width = source
        .split('\n')
        .nth(line)
        .map_or(0, |text| text.chars().count())
        + 1;
    let status = EditStatus {
        mode: if mode == "SELECT" { "SELECT" } else { "EDIT" },
        line: line + 1,
        col: col + 1,
        total_lines,
        line_width,
        modified,
        x_scroll,
    };
    capture_with(w, h, |buf, roles| {
        paint(
            &layout,
            &theme,
            content,
            scroll,
            x_scroll,
            None,
            buf,
            Some(roles),
        );
        paint_cursor(
            &theme,
            content,
            line.saturating_sub(scroll),
            display_column(line_at(source, line), col, DEFAULT_TAB_WIDTH).saturating_sub(x_scroll),
            buf,
            Some(roles),
        );
        paint_status_edit(
            path,
            &status,
            true,
            &theme,
            Rect::new(0, content_h, w, 1),
            buf,
        );
    })
}

#[allow(clippy::too_many_arguments)]
fn check_editor(
    key: &str,
    source: &str,
    w: u16,
    h: u16,
    cursor: (usize, usize),
    scroll: usize,
    x_scroll: usize,
    mode: &str,
    modified: bool,
) {
    let (screen, attr) = capture_editor(
        Path::new("notes.md"),
        source,
        w,
        h,
        cursor,
        scroll,
        x_scroll,
        mode,
        modified,
    );
    emit(key, w, h, scroll, &screen, &attr);
}

#[test]
fn golden_editor_pane_at_all_sizes() {
    let source = "# Title\n\nA paragraph of prose.\n\n- [ ] a task\n- [x] a done task\n\n\
                  ```rust\nfn main() {}\n```\n";
    for &(w, h) in SIZES {
        check_editor("edit", source, w, h, (2, 4), 0, 0, "EDIT", false);
    }
}

#[test]
fn golden_editor_shows_the_modified_marker() {
    let source = "# Title\n\nSome text.\n";
    check_editor("edit.modified", source, 60, 12, (2, 5), 0, 0, "EDIT", true);
}

#[test]
fn golden_editor_cursor_past_end_of_line() {
    // An insert cursor can rest one past the last char, over blank space.
    let source = "abc\ndef\n";
    check_editor("edit.eol", source, 60, 12, (1, 3), 0, 0, "EDIT", false);
}

#[test]
fn golden_editor_horizontal_pan_and_scroll() {
    let source = "short\n- a list item that runs well past the pane width so it must pan\ntail\n";
    check_editor("edit.xscroll", source, 40, 12, (1, 30), 0, 20, "EDIT", true);
    check_editor("edit.scroll", source, 40, 12, (2, 4), 1, 0, "EDIT", true);
}

#[allow(clippy::too_many_arguments)]
fn capture_editor_with_selection(
    path: &Path,
    source: &str,
    w: u16,
    h: u16,
    cursor: (usize, usize),
    selection: Option<((usize, usize), (usize, usize))>,
    scroll: usize,
    x_scroll: usize,
    mode: &str,
    modified: bool,
) -> (Vec<String>, Vec<String>) {
    let (screen, attr) =
        capture_editor(path, source, w, h, cursor, scroll, x_scroll, mode, modified);
    if selection.is_none() {
        return (screen, attr);
    }
    // Re-run the capture with the selection band painted under the cursor, so
    // the snapshot records both the text and what is selected.
    let layout = Layout::build(
        &source_doc(source, DEFAULT_TAB_WIDTH),
        w as usize,
        false,
        false,
        DEFAULT_TAB_WIDTH,
    );
    let theme = Theme::default();
    let content_h = h.saturating_sub(1);
    let content = Rect::new(0, 0, w, content_h);
    let (line, col) = cursor;
    let total_lines = source.split('\n').count();
    let line_width = source
        .split('\n')
        .nth(line)
        .map_or(0, |text| text.chars().count())
        + 1;
    let status = EditStatus {
        mode: if mode == "SELECT" { "SELECT" } else { "EDIT" },
        line: line + 1,
        col: col + 1,
        total_lines,
        line_width,
        modified,
        x_scroll,
    };
    let (start, end) = selection.expect("selection present");
    // Translated the way the editor translates them, by the same function:
    // a character offset is not a column, and a harness doing its own
    // arithmetic here would test the arithmetic instead of the paint.
    let (start, end) = selection_columns(
        source,
        Cursor::new(start.0, start.1),
        Cursor::new(end.0, end.1),
        DEFAULT_TAB_WIDTH,
    );
    capture_with(w, h, |buf, roles| {
        paint(
            &layout,
            &theme,
            content,
            scroll,
            x_scroll,
            None,
            buf,
            Some(roles),
        );
        paint_selection(
            &theme,
            content,
            start,
            end,
            scroll,
            x_scroll,
            buf,
            Some(roles),
        );
        paint_cursor(
            &theme,
            content,
            line.saturating_sub(scroll),
            display_column(line_at(source, line), col, DEFAULT_TAB_WIDTH).saturating_sub(x_scroll),
            buf,
            Some(roles),
        );
        paint_status_edit(
            path,
            &status,
            true,
            &theme,
            Rect::new(0, content_h, w, 1),
            buf,
        );
    })
}

#[allow(clippy::too_many_arguments)]
fn check_editor_selection(
    key: &str,
    source: &str,
    w: u16,
    h: u16,
    cursor: (usize, usize),
    selection: ((usize, usize), (usize, usize)),
    scroll: usize,
    x_scroll: usize,
    mode: &str,
) {
    let (screen, attr) = capture_editor_with_selection(
        Path::new("notes.md"),
        source,
        w,
        h,
        cursor,
        Some(selection),
        scroll,
        x_scroll,
        mode,
        true,
    );
    emit(key, w, h, scroll, &screen, &attr);
}

#[test]
fn golden_editor_selection() {
    let source = "alpha beta gamma\ndelta epsilon\nzeta\n";
    // A characterwise selection inside one line.
    check_editor_selection(
        "edit.select",
        source,
        60,
        12,
        (0, 9),
        ((0, 6), (0, 9)),
        0,
        0,
        "SELECT",
    );
    // A selection spanning lines: the middle row is covered whole.
    check_editor_selection(
        "edit.select.multi",
        source,
        60,
        12,
        (1, 5),
        ((0, 6), (1, 5)),
        0,
        0,
        "SELECT",
    );
}

/// A selection over text whose characters are not one column each. The
/// editor translates both ends through `selection_columns`; before it did,
/// the highlight sat beside the characters it covered.
#[test]
fn golden_editor_selection_over_wide_text() {
    let source = "a\t日本語 and more\nplain second line\n";
    check_editor_selection(
        "edit.select.wide",
        source,
        40,
        8,
        (0, 6),
        ((0, 2), (0, 5)),
        0,
        0,
        "SELECT",
    );
}

#[test]
fn golden_editor_selection_with_pan() {
    let source = "a long line that runs past the pane width so it must pan sideways\n";
    check_editor_selection(
        "edit.select.pan",
        source,
        40,
        10,
        (0, 26),
        ((0, 20), (0, 25)),
        0,
        15,
        "SELECT",
    );
}

#[test]
fn golden_reader_status_shows_the_modified_marker() {
    // Leaving the editor with unsaved edits must still say so: the marker is
    // on the reader's status line too, not only the editor's.
    let md = "# Title\n\nA paragraph.\n";
    let doc = render(md);
    let theme = Theme::default();
    for &(w, h) in &[(80u16, 12u16), (40, 8)] {
        let layout = Layout::build(&doc, w as usize, true, false, DEFAULT_TAB_WIDTH);
        let content_h = h.saturating_sub(1);
        let content = Rect::new(0, 0, w, content_h);
        let (screen, attr) = capture_with(w, h, |buf, roles| {
            paint(&layout, &theme, content, 0, 0, None, buf, Some(roles));
            paint_status(
                Path::new("notes.md"),
                &layout,
                0,
                0,
                true,
                true,
                true,
                &theme,
                Rect::new(0, content_h, w, 1),
                buf,
            );
        });
        emit("read.modified", w, h, 0, &screen, &attr);
    }
}

#[test]
fn golden_command_line_and_quit_prompt() {
    let md = "# Title\n\nBody.\n";
    let doc = render(md);
    let theme = Theme::default();
    let w = 60u16;
    let h = 10u16;
    let layout = Layout::build(&doc, w as usize, true, false, DEFAULT_TAB_WIDTH);
    let content_h = h.saturating_sub(1);
    let content = Rect::new(0, 0, w, content_h);
    let prompt_area = Rect::new(0, content_h.saturating_sub(1), w, 1);

    let draw = |text: &str, buf: &mut Buffer, roles: &mut Vec<Vec<Role>>| {
        paint(&layout, &theme, content, 0, 0, None, buf, Some(roles));
        paint_prompt(&theme, prompt_area, text, buf, Some(roles));
    };

    let (screen, attr) = capture_with(w, h, |buf, roles| draw(":wq", buf, roles));
    emit("cmdline", w, h, 0, &screen, &attr);

    let quit = "notes.md unsaved: save all and quit (w), quit anyway (q), cancel (esc)?";
    let (screen, attr) = capture_with(w, h, |buf, roles| draw(quit, buf, roles));
    emit("quitprompt", w, h, 0, &screen, &attr);
}

#[test]
fn every_theme_paints_the_same_document_the_same_way() {
    // The golden harness records roles, not colors - it is deliberately
    // color-blind - so a per-theme snapshot could not fail on the thing it
    // claims to cover. What matters is that a theme changes color and
    // nothing else: same text, same cells, same roles, at every size. That is
    // an assertion about the captures, not a file per theme.
    let source = "# Title\n\nSome *emphasis*, **strong** and `code`.\n\n- [ ] a task\n\n                  > a quote\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    for &(w, h) in SIZES {
        let mut baseline: Option<(Vec<String>, Vec<String>)> = None;
        for theme_name in ThemeName::all() {
            let theme = Theme::new(theme_name, Depth::TrueColor);
            let doc = render(source);
            let layout = Layout::build(&doc, w as usize, true, false, DEFAULT_TAB_WIDTH);
            let content_h = h.saturating_sub(1);
            let content = Rect::new(0, 0, w, content_h);
            let (screen, attr) = capture_with(w, h, |buf, roles| {
                paint(&layout, &theme, content, 0, 0, None, buf, Some(roles));
                paint_status(
                    Path::new("notes.md"),
                    &layout,
                    0,
                    0,
                    true,
                    false,
                    true,
                    &theme,
                    Rect::new(0, content_h, w, 1),
                    buf,
                );
            });
            match &baseline {
                None => baseline = Some((screen, attr)),
                Some((want_screen, want_attr)) => {
                    assert_eq!(
                        &screen, want_screen,
                        "{theme_name:?} changed the text at {w}x{h}"
                    );
                    assert_eq!(&attr, want_attr, "{theme_name:?} changed a role at {w}x{h}");
                }
            }
        }
    }
}

#[test]
fn colour_reduction_changes_the_colour_and_nothing_else() {
    // The same property one level down: dropping to 256 or 16 colors must
    // leave every role exactly where it was.
    let source = "# Title\n\nSome **strong** text and a `code` run.\n";
    let truecolor = Theme::new(ThemeName::Default, Depth::TrueColor);
    let (_, full_roles) = capture_document_with_theme(source, 40, 10, &truecolor);
    for depth in [Depth::Ansi256, Depth::Ansi16] {
        let theme = Theme::new(ThemeName::Default, depth);
        let (screen, attr) = capture_document_with_theme(source, 40, 10, &theme);
        assert_eq!(attr, full_roles, "roles moved at {depth:?}");
        assert_eq!(screen.len(), 10);
    }
}

/// Capture a document with an explicit theme.
fn capture_document_with_theme(
    md: &str,
    w: u16,
    h: u16,
    theme: &Theme,
) -> (Vec<String>, Vec<String>) {
    let doc = render(md);
    let layout = Layout::build(&doc, w as usize, true, false, DEFAULT_TAB_WIDTH);
    let area = Rect::new(0, 0, w, h);
    capture_with(w, h, |buf, roles| {
        paint(&layout, theme, area, 0, 0, None, buf, Some(roles));
    })
}

#[test]
fn golden_command_palette() {
    // The palette is a new overlay, so it gets goldens at three sizes plus a
    // narrow one, with and without a query.
    let theme = Theme::default();
    let rows: Vec<String> = emi::command::Command::table()
        .iter()
        .map(|spec| {
            let keys = if spec.keys.is_empty() {
                String::new()
            } else {
                format!("   {}", spec.keys)
            };
            format!(":{:<16} {}{}", spec.name, spec.description, keys)
        })
        .collect();

    for &(w, h) in SIZES {
        let (screen, attr) = capture_palette(&rows, "", 0, w, h, &theme);
        emit("palette", w, h, 0, &screen, &attr);
    }
    // A filtered palette, so the selection is not just row zero.
    let (screen, attr) = capture_palette(&rows, "sav", 0, 80, 24, &theme);
    emit("palette.query", 80, 24, 0, &screen, &attr);
}

/// Capture the palette overlay at one size.
fn capture_palette(
    rows: &[String],
    query: &str,
    selection: usize,
    w: u16,
    h: u16,
    theme: &Theme,
) -> (Vec<String>, Vec<String>) {
    let area = Rect::new(0, 0, w, h);
    let rows: Vec<String> = rows.to_vec();
    capture_with(w, h, |buf, roles| {
        paint_picker(
            theme,
            area,
            query,
            "type a command…",
            &rows,
            selection,
            buf,
            Some(roles),
        );
    })
}

#[test]
fn golden_split_windows() {
    let theme = Theme::default();
    let headings_doc = render(&read_fixture("headings"));
    let gfm_doc = render(&read_fixture("gfm"));
    let top_layout = Layout::build(&headings_doc, 80, true, false, DEFAULT_TAB_WIDTH);
    let bottom_layout = Layout::build(&gfm_doc, 80, true, false, DEFAULT_TAB_WIDTH);

    let top_path = Path::new("headings.md");
    let bottom_path = Path::new("gfm.md");

    let (screen, attr) = capture_with(80, 24, |buf, roles| {
        // A stacked split of the body: each window keeps its bottom row for a
        // status line; only the focused one is bright.
        let top_content = Rect::new(0, 0, 80, 11);
        let bottom_content = Rect::new(0, 12, 80, 11);
        paint(
            &top_layout,
            &theme,
            top_content,
            0,
            0,
            None,
            buf,
            Some(roles),
        );
        paint_status(
            top_path,
            &top_layout,
            0,
            0,
            true,
            false,
            false,
            &theme,
            Rect::new(0, 11, 80, 1),
            buf,
        );
        paint(
            &bottom_layout,
            &theme,
            bottom_content,
            0,
            0,
            None,
            buf,
            Some(roles),
        );
        paint_status(
            bottom_path,
            &bottom_layout,
            0,
            0,
            true,
            false,
            true,
            &theme,
            Rect::new(0, 23, 80, 1),
            buf,
        );
    });
    emit("split.stacked", 80, 24, 0, &screen, &attr);
}

/// A side-by-side split, laid out by the window tree rather than by the test:
/// the border column is the tree's arithmetic, which is the part worth
/// locking. Without the border the two documents' prose touches wherever it
/// fills both widths.
#[test]
fn golden_split_side_by_side() {
    let md = "Prose that fills the width of its pane and keeps going past the \
              point where a reader would want to know which document it is.\n";
    let doc = render(md);
    let theme = Theme::default();
    let (w, h) = (60u16, 10u16);
    let mut tree = Window::new(0);
    assert!(tree.split(0, Direction::SideBySide, 1));
    let body = Rect::new(0, 1, w, h - 1);
    let (leaves, borders) = tree.layout(body);
    let names = vec!["a.md".to_string(), "b.md".to_string()];
    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint_tabs(&theme, Rect::new(0, 0, w, 1), &names, 0, buf, Some(roles));
        for border in &borders {
            paint_border(&theme, *border, buf, Some(roles));
        }
        for (view, area) in &leaves {
            let layout = Layout::build(&doc, area.width as usize, true, false, DEFAULT_TAB_WIDTH);
            let content = Rect::new(area.x, area.y, area.width, area.height - 1);
            paint(&layout, &theme, content, 0, 0, None, buf, Some(roles));
            paint_status(
                Path::new(&names[*view]),
                &layout,
                0,
                0,
                true,
                false,
                *view == 0,
                &theme,
                Rect::new(area.x, area.y + area.height - 1, area.width, 1),
                buf,
            );
        }
    });
    emit("split.sidebyside", w, h, 0, &screen, &attr);
}

#[test]
fn golden_fuzzy_picker() {
    let theme = Theme::default();
    let rows: Vec<String> = vec![
        "notes/emi.md".to_string(),
        "notes/roadmap.md".to_string(),
        "docs/readme-notes.md".to_string(),
        "archive/old-readme.md".to_string(),
    ];
    let (w, h) = (44u16, 7u16);
    for (query, selection, tag) in [("", 0usize, "empty"), ("read", 1, "query")] {
        let (screen, attr) = capture_with(w, h, |buf, roles| {
            paint_picker(
                &theme,
                Rect::new(0, 0, w, h),
                query,
                "type to filter files…",
                &rows,
                selection,
                buf,
                Some(roles),
            );
        });
        emit(&format!("picker.{tag}"), w, h, 0, &screen, &attr);
    }
}

#[test]
fn golden_file_browser() {
    let theme = Theme::default();
    let rows: Vec<(String, Role)> = vec![
        ("notes/".to_string(), Role::BrowserDir),
        ("src/".to_string(), Role::BrowserDir),
        ("README.md".to_string(), Role::BrowserFile),
        ("emi.md".to_string(), Role::BrowserFile),
    ];
    let (w, h) = (44u16, 7u16);
    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint_browser(
            &theme,
            Rect::new(0, 0, w, h),
            Path::new("~/Projects/emi"),
            &rows,
            2,
            buf,
            Some(roles),
        );
    });
    emit("browser.open", w, h, 0, &screen, &attr);
}

#[test]
fn golden_links_overlay() {
    let theme = Theme::default();
    let rows: Vec<(String, Role)> = vec![
        ("docs  →  docs/a.md".to_string(), Role::LinkItem),
        ("the note  →  Note Name".to_string(), Role::LinkItem),
        ("↗  https://example.com".to_string(), Role::LinkItem),
        ("missing  →  gone.md".to_string(), Role::LinkItem),
    ];
    let (w, h) = (48u16, 7u16);
    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint_list_overlay(
            &theme,
            Rect::new(0, 0, w, h),
            "Links",
            Role::LinkTitle,
            &rows,
            2,
            Role::LinkActive,
            buf,
            Some(roles),
        );
    });
    emit("links.open", w, h, 0, &screen, &attr);
}

#[test]
fn golden_cross_file_search() {
    let theme = Theme::default();
    let rows: Vec<String> = vec![
        "a.md:1  alpha".to_string(),
        "sub/b.md:3  needle here".to_string(),
        "sub/b.md:4  more needle".to_string(),
    ];
    let (w, h) = (52u16, 7u16);
    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint_picker(
            &theme,
            Rect::new(0, 0, w, h),
            "needle",
            "type to search files…",
            &rows,
            1,
            buf,
            Some(roles),
        );
    });
    emit("file_search.query", w, h, 0, &screen, &attr);
}

#[test]
fn golden_replace_all_overlay() {
    let theme = Theme::default();
    let rows: Vec<(String, Role)> = vec![
        ("[x] a.md:1  one cat two cat".to_string(), Role::Picker),
        ("[x] sub/b.md:4  cat again".to_string(), Role::Picker),
        ("[ ] c.md:2  no cat here".to_string(), Role::Picker),
    ];
    let (w, h) = (56u16, 7u16);
    let (screen, attr) = capture_with(w, h, |buf, roles| {
        paint_list_overlay(
            &theme,
            Rect::new(0, 0, w, h),
            "[find: cat]  replace: dog",
            Role::Prompt,
            &rows,
            1,
            Role::PickerActive,
            buf,
            Some(roles),
        );
    });
    emit("replace.open", w, h, 0, &screen, &attr);
}

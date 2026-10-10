//! Golden-screen tests for the milestone 1 renderer.
//!
//! Each fixture is rendered at a set of terminal sizes (three regular and one
//! narrow) and compared against a stored snapshot under tests/golden. A
//! snapshot records the screen text and, per cell, a single character code for
//! the semantic role, so style drift shows up as a diff too.
//!
//! Regenerate snapshots with `EMI_UPDATE_GOLDEN=1 cargo test`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use emi::core::md::render;
use emi::core::model::Role;
use emi::ui::{Theme, paint};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

const FIXTURES: &[&str] = &["headings", "emphasis", "lists", "code", "quotes", "inline"];

/// Three regular sizes plus a narrow one.
const SIZES: &[(u16, u16)] = &[(80, 30), (60, 20), (40, 12), (24, 10)];

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(format!("{name}.md"))
}

fn golden_path(name: &str, w: u16, h: u16, scroll: usize) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("golden")
        .join(format!("{name}.{w}x{h}.s{scroll}.golden"))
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
        Role::ListBullet => 'b',
        Role::ListNumber => 'n',
        Role::Link => 'l',
        Role::ImagePlaceholder => 'i',
        Role::ThematicBreak => '-',
        Role::StatusLine => 'S',
    }
}

/// Render `md` into a `w`x`h` terminal at `scroll` and return the screen lines
/// and the per-cell role codes.
fn capture(md: &str, w: u16, h: u16, scroll: usize) -> (Vec<String>, Vec<String>) {
    let doc = render(md);
    let theme = Theme;
    let backend = TestBackend::new(w, h);
    let mut terminal = Terminal::new(backend).expect("terminal from test backend");
    let mut roles: Vec<Vec<Role>> = vec![vec![Role::Plain; w as usize]; h as usize];
    let snapshot: RefCell<Option<Buffer>> = RefCell::new(None);

    terminal
        .draw(|frame| {
            paint(
                &doc,
                &theme,
                Rect::new(0, 0, w, h),
                scroll,
                frame.buffer_mut(),
                Some(&mut roles),
            );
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

fn check_case(name: &str, w: u16, h: u16, scroll: usize) {
    let md = std::fs::read_to_string(fixture_path(name)).expect("fixture readable");
    let (screen, attr) = capture(&md, w, h, scroll);
    let path = golden_path(name, w, h, scroll);
    let expected = golden_text(w, h, scroll, &screen, &attr);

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
        "golden mismatch for {name} at {w}x{h} scroll {scroll}"
    );
}

#[test]
fn golden_at_all_sizes() {
    for fixture in FIXTURES {
        for &(w, h) in SIZES {
            check_case(fixture, w, h, 0);
        }
    }
}

#[test]
fn golden_scrolled_viewport() {
    check_case("code", 60, 20, 3);
    check_case("headings", 80, 30, 7);
}

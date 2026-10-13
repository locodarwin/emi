//! Turning a rendered document back into text.
//!
//! The copy-rendered-output command hands a document to the clipboard in a
//! shape that survives being pasted somewhere else: plain text for a plain
//! destination, ANSI for a terminal. Both are built from the same
//! [`RenderedDoc`] the reader paints, so what gets copied is what was on
//! screen, not a second parse of the source.
//!
//! This is the inverse of `md.rs`. That module goes source to rows; this goes
//! rows to text. It deliberately does not re-parse: a document that renders
//! with a quirk should copy with the same quirk rather than quietly come out
//! differently.

use crate::core::model::RenderedDoc;

/// The document as plain text, one line per rendered row.
///
/// Blank spacer rows become empty lines, so paragraph spacing survives the
/// round trip into a text editor.
pub fn plain(doc: &RenderedDoc) -> String {
    let mut out = String::new();
    for (index, row) in doc.rows.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        for span in &row.spans {
            // A heading's marks are on the page since milestone 18 so the
            // level can be seen; the plain copy is the words without the
            // markup, and the marks are markup.
            if is_heading_marks(span) {
                continue;
            }
            out.push_str(&span.text);
        }
    }
    out
}

/// Whether a span is the `# ` a heading row starts with: the heading's own
/// role, and nothing in it but marks and the space after them.
fn is_heading_marks(span: &crate::core::model::Span) -> bool {
    matches!(span.role, crate::core::model::Role::Heading(_))
        && span.text.ends_with(' ')
        && span.text.trim_end().chars().all(|ch| ch == '#')
        && !span.text.trim_end().is_empty()
}

/// The document as lines of `(text, role)` runs, for a caller that wants to
/// style the spans itself - the ANSI copy does exactly that.
///
/// Each rendered row is one line, blank rows included, so line numbers line up
/// with what the reader shows.
pub fn runs(doc: &RenderedDoc) -> Vec<Vec<(String, crate::core::model::Role)>> {
    doc.rows
        .iter()
        .map(|row| {
            row.spans
                .iter()
                .map(|span| (span.text.clone(), span.role))
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{plain, runs};
    use crate::core::md::render;
    use crate::core::model::Role;

    #[test]
    fn plain_text_keeps_the_readings_own_line_structure() {
        let doc = render("# Title\n\nA paragraph.\n\n- one\n- two\n");
        let text = plain(&doc);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "Title");
        assert_eq!(lines[1], "");
        assert_eq!(lines[2], "A paragraph.");
    }

    #[test]
    fn plain_text_drops_the_markup_but_keeps_the_words() {
        let doc = render("Some **bold** and *italic* and `code`.\n");
        let text = plain(&doc);
        assert!(text.contains("bold"), "got {text:?}");
        assert!(text.contains("italic"), "got {text:?}");
        assert!(text.contains("code"), "got {text:?}");
        // The delimiters are not part of the reading.
        assert!(!text.contains("**"), "got {text:?}");
    }

    #[test]
    fn plain_text_keeps_code_blocks_verbatim() {
        let doc = render("```\nlet x = 1;\n```\n");
        let text = plain(&doc);
        assert!(text.contains("let x = 1;"), "got {text:?}");
    }

    #[test]
    fn runs_carry_the_role_of_each_span() {
        let doc = render("# Title\n");
        let lines = runs(&doc);
        assert_eq!(lines.len(), doc.rows.len());
        // The marks are a span of their own, in the heading's role, so the
        // ANSI copy shows them as the screen does.
        let heading = &lines[0];
        assert_eq!(heading[0].1, Role::Heading(1));
        assert_eq!(heading[0].0, "# ");
        assert_eq!(heading[1].0, "Title");
    }

    #[test]
    fn every_rendered_row_becomes_one_run_line() {
        let doc = render("# A\n\ntext\n\n- b\n");
        // `runs` emits one line per rendered row, so a caller can count rows
        // the same way the reader does.
        assert_eq!(runs(&doc).len(), doc.rows.len());
        // `plain` joins those same rows with newlines.
        assert_eq!(plain(&doc).matches('\n').count() + 1, doc.rows.len());
    }

    #[test]
    fn an_empty_document_renders_to_an_empty_string() {
        let doc = render("");
        assert_eq!(plain(&doc), "");
    }
}

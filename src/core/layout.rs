//! Per-width layout: soft word wrap and the display-row index.
//!
//! A [`RenderedDoc`](crate::core::model::RenderedDoc) holds one row per
//! logical line of the rendered markdown. The terminal is narrower than the
//! rows exceed, so before painting we lay the rows out at the current width:
//! paragraphs and other wrappable rows split at word boundaries, while code,
//! tables, rules and frontmatter stay fixed and pan horizontally instead. The
//! result is a flat list of display rows the viewport scrolls over.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::core::model::{RenderedDoc, Role, Span, push_span};

/// One display row after layout.
#[derive(Debug, Clone)]
pub struct LayoutRow {
    /// Index into the source `RenderedDoc.rows`.
    pub logical: usize,
    /// 1-based source line this display row belongs to.
    pub source_line: usize,
    /// The spans to draw: the wrapped slice for soft-wrapped rows, the full
    /// row for fixed ones.
    pub spans: Vec<Span>,
    /// When true the row never wraps; horizontal scroll applies instead.
    pub fixed: bool,
    /// Vertical spacer with no content (kept so scroll math stays stable).
    pub blank: bool,
}

/// A document laid out at one width.
#[derive(Debug, Clone)]
pub struct Layout {
    pub rows: Vec<LayoutRow>,
    /// For each logical row, the index of its first display row.
    first_display: Vec<usize>,
}

impl Layout {
    /// Lay `doc` out for a content area `width` columns wide.
    ///
    /// With `wrap` enabled, non-fixed rows are soft-wrapped at word
    /// boundaries. When `collapse_frontmatter` is set, the frontmatter block
    /// is replaced by a single summary row.
    pub fn build(
        doc: &RenderedDoc,
        width: usize,
        wrap: bool,
        collapse_frontmatter: bool,
    ) -> Layout {
        let mut rows: Vec<LayoutRow> = Vec::new();
        let mut first_display: Vec<usize> = Vec::with_capacity(doc.rows.len());
        let fm_count = doc
            .rows
            .iter()
            .filter(|row| is_frontmatter_content(row))
            .count();
        let mut fm_shown = false;
        for (logical, row) in doc.rows.iter().enumerate() {
            if is_frontmatter_content(row) && collapse_frontmatter {
                if fm_shown {
                    first_display.push(rows.len());
                    continue;
                }
                fm_shown = true;
                rows.push(LayoutRow {
                    logical,
                    source_line: row.source_line,
                    spans: vec![Span::new(
                        Role::Frontmatter,
                        format!("metadata block, {fm_count} lines (f to expand)"),
                    )],
                    fixed: true,
                    blank: false,
                });
                first_display.push(rows.len() - 1);
                continue;
            }
            let display = if wrap && !row.fixed {
                wrap_row(&row.spans, width)
            } else {
                vec![row.spans.clone()]
            };
            for (i, spans) in display.into_iter().enumerate() {
                rows.push(LayoutRow {
                    logical,
                    source_line: row.source_line,
                    spans,
                    fixed: row.fixed,
                    blank: row.blank,
                });
                if i == 0 {
                    first_display.push(rows.len() - 1);
                }
            }
        }
        Layout {
            rows,
            first_display,
        }
    }

    /// The first display row produced for a logical row.
    pub fn display_row_for_logical(&self, logical: usize) -> Option<usize> {
        self.first_display.get(logical).copied()
    }

    /// The first display row whose source line is at or after `line`.
    pub fn display_row_for_source_line(&self, line: usize) -> Option<usize> {
        self.rows.iter().position(|row| row.source_line >= line)
    }

    /// Row text, used for search hit highlighting per display row.
    pub fn row_text(row: &LayoutRow) -> String {
        row.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

fn is_frontmatter_content(row: &crate::core::model::Row) -> bool {
    !row.blank
        && !row.spans.is_empty()
        && row.spans.iter().all(|span| span.role == Role::Frontmatter)
}

/// Word-wrap `spans` into display rows of at most `width` columns. Rows that
/// already fit are returned untouched.
fn wrap_row(spans: &[Span], width: usize) -> Vec<Vec<Span>> {
    if spans.is_empty() {
        return vec![Vec::new()];
    }
    if width == 0 || total_width(spans) <= width {
        return vec![spans.to_vec()];
    }
    let (prefix, content) = split_prefix(spans);
    let words = tokenize(&content);
    let available = width.saturating_sub(total_width(&prefix)).max(1);
    let lines = fill(&words, available);
    if lines.is_empty() {
        // Nothing to wrap: the prefix alone is as wide as the pane. The row
        // still has to be produced, because `first_display` indexes display
        // rows by logical row and a missing one slides every index after it.
        return vec![render_line(&prefix, &[])];
    }
    lines
        .into_iter()
        .map(|line| render_line(&prefix, &line))
        .collect()
}

/// The column width of a span run.
fn total_width(spans: &[Span]) -> usize {
    spans
        .iter()
        .map(|span| UnicodeWidthStr::width(span.text.as_str()))
        .sum()
}

/// Split off the leading spans every wrapped line has to repeat: the
/// paragraph indent, and the container markers of any blockquote or callout
/// the row sits inside.
///
/// A marker belongs to the block, not to its first line. Wrapping it along
/// with the text put a `> ` on the first display row of a quote and nothing
/// on the rest, which reads as a quote that ends mid-sentence; a callout's
/// bar stopping halfway down reads as broken outright. Repeating the prefix
/// is what this function already did for the indent, and the markers want
/// exactly the same treatment.
fn split_prefix(spans: &[Span]) -> (Vec<Span>, Vec<Span>) {
    let split_at = spans
        .iter()
        .position(|span| {
            !span.role.is_block_marker() && !span.text.chars().all(char::is_whitespace)
        })
        .unwrap_or(spans.len());
    (spans[..split_at].to_vec(), spans[split_at..].to_vec())
}

/// Split the content into (role, word) pairs, one per whitespace-delimited
/// word. Each word lives inside a single span, so it carries one role.
fn tokenize(spans: &[Span]) -> Vec<(Role, String)> {
    let mut words = Vec::new();
    for span in spans {
        for word in span.text.split_whitespace() {
            words.push((span.role, word.to_string()));
        }
    }
    words
}

/// Greedy word fill at `available` columns (after the indent). Words wider
/// than the line are hard-split.
fn fill(words: &[(Role, String)], available: usize) -> Vec<Vec<(Role, String)>> {
    let mut lines: Vec<Vec<(Role, String)>> = Vec::new();
    let mut line: Vec<(Role, String)> = Vec::new();
    let mut line_w = 0usize;
    for (role, word) in words {
        let word_w = UnicodeWidthStr::width(word.as_str());
        if word_w == 0 {
            continue;
        }
        if word_w > available {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            for piece in split_word(word, available) {
                line.push((*role, piece));
                lines.push(std::mem::take(&mut line));
            }
            line_w = 0;
            continue;
        }
        let join = usize::from(!line.is_empty());
        if line_w + join + word_w > available {
            lines.push(std::mem::take(&mut line));
            line_w = 0;
        }
        // `join` is recomputed rather than reused: the line may have been
        // flushed above, in which case this word is now the first on it and
        // costs no separator. Asking `!line.is_empty()` after the push was
        // the old reading, and it is always true, so every line's width came
        // out one column over and every pane wrapped one column narrow.
        let join = usize::from(!line.is_empty());
        line.push((*role, word.clone()));
        line_w += join + word_w;
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Split one over-long word into pieces that each fit `width`, by character
/// width.
fn split_word(word: &str, width: usize) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0usize;
    for ch in word.chars() {
        let ch_w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if cur_w + ch_w > width && !cur.is_empty() {
            pieces.push(std::mem::take(&mut cur));
            cur_w = 0;
        }
        cur.push(ch);
        cur_w += ch_w;
    }
    if !cur.is_empty() {
        pieces.push(cur);
    }
    pieces
}

/// Rebuild spans for one wrapped line: indent, then words joined by a single
/// space each.
fn render_line(prefix: &[Span], words: &[(Role, String)]) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for span in prefix {
        spans.push(span.clone());
    }
    for (i, (role, word)) in words.iter().enumerate() {
        if i > 0 {
            push_span(&mut spans, Role::Plain, " ");
        }
        push_span(&mut spans, *role, word);
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::wrap_row;
    use crate::core::layout::Layout;
    use crate::core::md::render;
    use crate::core::model::{CalloutKind, Role, Span};

    fn text(spans: &[Vec<Span>]) -> Vec<String> {
        spans
            .iter()
            .map(|line| {
                line.iter()
                    .map(|span| span.text.as_str())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn short_row_is_returned_untouched() {
        let spans = vec![Span::new(Role::Plain, "hello world")];
        let wrapped = wrap_row(&spans, 40);
        assert_eq!(text(&wrapped), vec!["hello world"]);
        assert_eq!(wrapped[0][0].role, Role::Plain);
    }

    #[test]
    fn long_row_wraps_at_word_boundaries() {
        let spans = vec![Span::new(Role::Plain, "one two three four five six")];
        let wrapped = wrap_row(&spans, 11);
        let rows = text(&wrapped);
        assert_eq!(rows, vec!["one two", "three four", "five six"]);
    }

    #[test]
    fn roles_survive_wrapping_and_stay_ordered() {
        let spans = vec![
            Span::new(Role::Plain, "plain words "),
            Span::new(Role::Strong, "strong words "),
            Span::new(Role::Plain, "more"),
        ];
        let wrapped = wrap_row(&spans, 15);
        let rows = text(&wrapped);
        assert_eq!(rows, vec!["plain words", "strong words", "more"]);
        let roles: Vec<Role> = wrapped[0].iter().map(|s| s.role).collect();
        assert_eq!(roles, vec![Role::Plain]);
        assert_eq!(wrapped[1][0].role, Role::Strong);
    }

    #[test]
    fn overlength_word_is_hard_split() {
        let spans = vec![Span::new(
            Role::InlineCode,
            "supercalifragilisticexpialidocious",
        )];
        let wrapped = wrap_row(&spans, 10);
        let rows = text(&wrapped);
        assert!(rows.len() >= 3);
        for row in &rows {
            assert!(row.chars().count() <= 12);
        }
        assert_eq!(rows.concat(), "supercalifragilisticexpialidocious");
    }

    #[test]
    fn indent_prefix_is_repeated_on_each_line() {
        let spans = vec![
            Span::new(Role::Plain, "  "),
            Span::new(
                Role::Plain,
                "indented sentence that definitely exceeds the width given",
            ),
        ];
        let wrapped = wrap_row(&spans, 20);
        let rows = text(&wrapped);
        assert!(rows.len() > 1);
        for row in &rows {
            assert!(row.starts_with("  "));
        }
    }

    #[test]
    fn layout_build_reports_display_mapping_and_fixed_rows() {
        let doc = render(
            "```\nlet x = 1;\n```\n\n# Heading\n\nA paragraph with many words that will wrap.\n",
        );
        let layout = Layout::build(&doc, 12, true, false);
        // The code block row (logical 0) is untouched and fixed.
        let code_display = layout.display_row_for_logical(0).expect("code logical row");
        assert_eq!(code_display, 0);
        assert!(layout.rows[code_display].fixed);
        // The heading row (logical 2) still maps to its first display row.
        assert_eq!(layout.display_row_for_logical(2), Some(2));
        // The paragraph (logical 4) wrapped into more display rows than one.
        let para_start = layout
            .display_row_for_logical(4)
            .expect("paragraph logical row has a display row");
        let wrapped_count = layout.rows.iter().filter(|lr| lr.logical == 4).count();
        assert!(wrapped_count > 1);
        assert!(!layout.rows[para_start].fixed);
    }

    #[test]
    fn frontmatter_collapse_reduces_rows() {
        let doc = render("---\ntitle: X\ntags: [a]\n---\n\n# Body\n");
        let wide = Layout::build(&doc, 80, true, false);
        let collapsed = Layout::build(&doc, 80, true, true);
        // Wide: frontmatter occupies 2 content rows (plus blank spacers), so
        // collapsed must be strictly shorter.
        assert!(collapsed.rows.len() < wide.rows.len());
        let summary = &collapsed.rows[0];
        assert!(
            summary
                .spans
                .iter()
                .any(|s| s.role == Role::Frontmatter && s.text.contains("metadata"))
        );
    }

    // -- container markers across a wrap -------------------------------------

    #[test]
    fn a_line_that_exactly_fills_the_pane_is_not_broken_early() {
        // "aaa bbb" is seven columns at a width of seven. Charging the first
        // word for a separator it does not have put "bbb" on its own row and
        // cost every pane a column.
        let spans = vec![Span::new(Role::Plain, "aaa bbb ccc")];
        assert_eq!(text(&wrap_row(&spans, 7)), vec!["aaa bbb", "ccc"]);
    }

    #[test]
    fn a_wrapped_blockquote_keeps_its_marker_on_every_row() {
        let spans = vec![
            Span::new(Role::BlockQuote, "> "),
            Span::new(Role::Plain, "one two three four five six"),
        ];
        let wrapped = wrap_row(&spans, 13);
        assert_eq!(
            text(&wrapped),
            vec!["> one two", "> three four", "> five six"]
        );
        // And it is still a marker on the continuation rows, not prose.
        for row in &wrapped {
            assert_eq!(row[0].role, Role::BlockQuote);
            assert_eq!(row[0].text, "> ");
        }
    }

    #[test]
    fn the_marker_width_comes_off_the_wrap_width() {
        // Not the full width: a row prefixed with `> ` has two columns fewer
        // for its text, or the marker pushes the last word over the edge.
        let spans = vec![
            Span::new(Role::BlockQuote, "> "),
            Span::new(Role::Plain, "aaa bbb ccc"),
        ];
        let wrapped = wrap_row(&spans, 12);
        for row in text(&wrapped) {
            assert!(row.chars().count() <= 12, "{row:?} is wider than the pane");
        }
        // Undeducted, `ccc` would have fitted and the row would have come out
        // 13 columns wide in a 12-column pane.
        assert_eq!(text(&wrapped), vec!["> aaa bbb", "> ccc"]);
    }

    #[test]
    fn a_wrapped_callout_keeps_its_bar_on_every_row() {
        let spans = vec![
            Span::new(Role::Callout(CalloutKind::Warning), "▌ "),
            Span::new(Role::Plain, "one two three four"),
        ];
        let wrapped = wrap_row(&spans, 14);
        assert_eq!(text(&wrapped), vec!["▌ one two", "▌ three four"]);
        for row in &wrapped {
            assert_eq!(row[0].role, Role::Callout(CalloutKind::Warning));
        }
    }

    #[test]
    fn nested_markers_all_repeat_in_order() {
        let spans = vec![
            Span::new(Role::BlockQuote, "> "),
            Span::new(Role::Callout(CalloutKind::Note), "▌ "),
            Span::new(Role::Plain, "one two three four"),
        ];
        let wrapped = wrap_row(&spans, 16);
        assert_eq!(text(&wrapped), vec!["> ▌ one two", "> ▌ three four"]);
        let roles: Vec<Role> = wrapped[1].iter().map(|span| span.role).collect();
        assert_eq!(roles[0], Role::BlockQuote);
        assert_eq!(roles[1], Role::Callout(CalloutKind::Note));
    }

    #[test]
    fn a_callout_title_wraps_under_the_bar_and_stays_a_title() {
        let spans = vec![
            Span::new(Role::Callout(CalloutKind::Tip), "▌ "),
            Span::new(
                Role::CalloutTitle(CalloutKind::Tip),
                "A very long overridden title",
            ),
        ];
        let wrapped = wrap_row(&spans, 16);
        assert_eq!(
            text(&wrapped),
            vec!["▌ A very long", "▌ overridden", "▌ title"]
        );
        for row in &wrapped {
            assert_eq!(row[0].role, Role::Callout(CalloutKind::Tip));
            assert_eq!(row[1].role, Role::CalloutTitle(CalloutKind::Tip));
        }
    }

    #[test]
    fn a_list_marker_does_not_repeat() {
        // A bullet names one item; repeating it down the wrap would invent
        // list items that are not in the document. Only container markers,
        // which name the block the whole row sits in, come along.
        let spans = vec![
            Span::new(Role::ListBullet, "• "),
            Span::new(Role::Plain, "one two three four"),
        ];
        let wrapped = wrap_row(&spans, 12);
        assert_eq!(text(&wrapped), vec!["• one two", "three four"]);
    }

    #[test]
    fn a_marker_wider_than_the_pane_still_yields_a_row() {
        // Dropping the row would slide every display-row index after it, and
        // `first_display` maps logical rows onto those indices.
        let spans = vec![
            Span::new(Role::BlockQuote, "> "),
            Span::new(Role::Plain, "text"),
        ];
        let wrapped = wrap_row(&spans, 1);
        assert!(!wrapped.is_empty());
    }

    #[test]
    fn a_quote_spacer_row_survives_a_narrow_pane() {
        // A row that is only a marker already fits, so it comes back as it
        // was rather than through the wrapper.
        let spans = vec![Span::new(Role::BlockQuote, "> ")];
        assert_eq!(text(&wrap_row(&spans, 4)), vec!["> "]);
    }

    #[test]
    fn a_wrapped_quote_keeps_one_display_row_per_logical_row_mapping() {
        // The end-to-end check: a document whose quote wraps still maps every
        // logical row to the display row it starts on.
        let doc = render("> one two three four five six seven eight nine ten\n");
        let layout = Layout::build(&doc, 14, true, false);
        assert!(layout.rows.len() > 1, "the quote has to have wrapped");
        assert_eq!(layout.display_row_for_logical(0), Some(0));
        for row in &layout.rows {
            assert_eq!(row.spans[0].role, Role::BlockQuote);
        }
    }
}

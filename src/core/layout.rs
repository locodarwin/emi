//! Per-width layout: soft word wrap and the display-row index.
//!
//! A [`RenderedDoc`](crate::core::model::RenderedDoc) holds one row per
//! logical line of the rendered markdown. The terminal is narrower than the
//! rows exceed, so before painting we lay the rows out at the current width:
//! paragraphs and other wrappable rows split at word boundaries, while code,
//! tables, rules and frontmatter stay fixed and pan horizontally instead. The
//! result is a flat list of display rows the viewport scrolls over.

use std::collections::HashMap;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::core::edit;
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

impl LayoutRow {
    /// The span covering one screen column of this row.
    ///
    /// Columns, not characters: a wide character is two of the first and one
    /// of the second, and a mouse lands on a column. The caller adds the pan
    /// for a `fixed` row, which is the only kind that has one.
    pub fn span_at(&self, column: usize) -> Option<&Span> {
        let mut at = 0usize;
        for span in &self.spans {
            let width = UnicodeWidthStr::width(span.text.as_str());
            if column < at + width {
                return Some(span);
            }
            at += width;
        }
        None
    }
}

/// What the layout needs to reserve rows for pictures: the terminal's cell
/// size in pixels, the most rows one picture may take, and each image's
/// pixel size by target. Without one, an image is its placeholder and
/// nothing more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImagePlan {
    pub cell: (u32, u32),
    pub max_rows: usize,
    pub sizes: HashMap<String, (u32, u32)>,
}

/// The rows reserved for one picture: the target it shows, where its rows
/// start among the display rows, how many there are, and how many columns
/// it is scaled into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub target: String,
    pub row: usize,
    pub rows: usize,
    pub cols: usize,
}

/// The cell box a picture of `px_w` by `px_h` pixels takes, at most `width`
/// columns and `max_rows` rows, keeping its shape: as wide as the picture
/// is, or as wide as the pane and the height allow.
///
/// The terminal stretches the picture over the box, and a box is whole
/// cells, so its shape is only near the picture's: 640 by 480 is 22.9 rows
/// of 21 pixels, and in 23 it is drawn a little tall. Of the boxes up to a
/// seventh narrower the one nearest in shape is taken, a wider one before a
/// narrower where they are as good.
pub fn fit(
    px_w: u32,
    px_h: u32,
    cell: (u32, u32),
    width: usize,
    max_rows: usize,
) -> Option<(usize, usize)> {
    if px_w == 0 || px_h == 0 || cell.0 == 0 || cell.1 == 0 || width == 0 || max_rows == 0 {
        return None;
    }
    let (cw, ch) = (f64::from(cell.0), f64::from(cell.1));
    let (pw, ph) = (f64::from(px_w), f64::from(px_h));
    // The rows that go with one column.
    let slope = cw * ph / pw / ch;
    let most = (pw / cw)
        .ceil()
        .min(width as f64)
        .min((max_rows as f64 / slope).round())
        .max(1.0);
    let least = (most * 6.0 / 7.0).ceil() as usize;
    let mut best = (f64::MAX, (1, 1));
    for cols in (least..=most as usize).rev() {
        let exact = cols as f64 * slope;
        let rows = exact.round().clamp(1.0, max_rows as f64);
        let off = (rows - exact).abs() / exact + (most - cols as f64) / most / 10.0;
        if off < best.0 {
            best = (off, (cols, rows as usize));
        }
    }
    Some(best.1)
}

/// A document laid out at one width.
#[derive(Debug, Clone)]
pub struct Layout {
    pub rows: Vec<LayoutRow>,
    /// The pictures this layout reserved rows for, in document order.
    pub images: Vec<Placement>,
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
        tab_width: usize,
    ) -> Layout {
        Self::build_with_images(doc, width, wrap, collapse_frontmatter, tab_width, None)
    }

    /// [`Layout::build`], reserving rows under each image placeholder for
    /// the picture itself when `plan` says how big one is. The reserved
    /// rows are empty, claim the placeholder's logical row and source line,
    /// and are `fixed` so nothing tries to wrap them; the placeholder row
    /// stays above them as the caption.
    pub fn build_with_images(
        doc: &RenderedDoc,
        width: usize,
        wrap: bool,
        collapse_frontmatter: bool,
        tab_width: usize,
        plan: Option<&ImagePlan>,
    ) -> Layout {
        let mut rows: Vec<LayoutRow> = Vec::new();
        let mut images: Vec<Placement> = Vec::new();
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
            // A tab is drawn as `tab_width` columns, here, where document
            // rows become screen rows. Left in the text it reached the
            // painter, which could give it no cell: written into one, a tab
            // makes the terminal jump to its next stop and shifts the rest
            // of the row, and the width arithmetic had counted it as nothing.
            // So the painter dropped it, and a tab-indented code block lost
            // its indentation. The same flat expansion the editor uses, so a
            // tab is the same width on both sides of `i`.
            let spans: Vec<Span> = row
                .spans
                .iter()
                .map(|span| Span::new(span.role, edit::expand_tabs(&span.text, tab_width)))
                .collect();
            let display = if wrap && !row.fixed {
                wrap_row(&spans, width)
            } else {
                vec![spans]
            };
            for (i, spans) in display.into_iter().enumerate() {
                rows.push(LayoutRow {
                    logical,
                    source_line: row.source_line,
                    spans,
                    // `fixed` means "this row does not wrap, so it pans". A
                    // code row is that by nature; with wrap off, every row
                    // is. Before this, `z` turned wrap off and left the tail
                    // of every long paragraph clipped and unreachable,
                    // because the painter panned only the rows born fixed.
                    fixed: row.fixed || !wrap,
                    blank: row.blank,
                });
                if i == 0 {
                    first_display.push(rows.len() - 1);
                }
            }
            let Some(plan) = plan else {
                continue;
            };
            for image in doc.images.iter().filter(|image| image.row == logical) {
                let Some(&(px_w, px_h)) = plan.sizes.get(&image.target) else {
                    continue;
                };
                let Some((cols, count)) = fit(px_w, px_h, plan.cell, width, plan.max_rows) else {
                    continue;
                };
                let first = rows.len();
                for _ in 0..count {
                    rows.push(LayoutRow {
                        logical,
                        source_line: row.source_line,
                        spans: Vec::new(),
                        fixed: true,
                        blank: false,
                    });
                }
                images.push(Placement {
                    target: image.target.clone(),
                    row: first,
                    rows: count,
                    cols,
                });
            }
        }
        Layout {
            rows,
            images,
            first_display,
        }
    }

    /// Rows laid out already, to paint as they are.
    pub fn of(rows: Vec<LayoutRow>) -> Layout {
        Layout {
            rows,
            images: Vec::new(),
            first_display: Vec::new(),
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
pub(crate) fn wrap_row(spans: &[Span], width: usize) -> Vec<Vec<Span>> {
    if spans.is_empty() {
        return vec![Vec::new()];
    }
    if width == 0 || total_width(spans) <= width {
        return vec![spans.to_vec()];
    }
    let (prefix, content) = split_prefix(spans);
    let words = tokenize(&content);
    let available = width.saturating_sub(prefix.width()).max(1);
    let lines = fill(&words, available);
    if lines.is_empty() {
        // Nothing to wrap: the prefix alone is as wide as the pane. The row
        // still has to be produced, because `first_display` indexes display
        // rows by logical row and a missing one slides every index after it.
        return vec![render_line(&prefix, &[], true)];
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| render_line(&prefix, &line, i == 0))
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
fn split_prefix(spans: &[Span]) -> (Prefix, Vec<Span>) {
    let split_at = spans
        .iter()
        .position(|span| {
            !span.role.is_block_marker() && !span.text.chars().all(char::is_whitespace)
        })
        .unwrap_or(spans.len());
    let repeated = spans[..split_at].to_vec();
    let rest = &spans[split_at..];
    // Whatever follows the repeated part may be the marker that opens the
    // block. It is drawn once and then stood in for by its own width.
    match rest.split_first() {
        Some((first, tail)) if first.role.is_hanging_marker() => (
            Prefix {
                repeated,
                marker: Some(first.clone()),
            },
            tail.to_vec(),
        ),
        _ => (
            Prefix {
                repeated,
                marker: None,
            },
            rest.to_vec(),
        ),
    }
}

/// What stands in front of every wrapped line of one logical row.
struct Prefix {
    /// Repeated verbatim on every line: the paragraph indent, and the
    /// container markers of any blockquote or callout the row sits inside.
    repeated: Vec<Span>,
    /// The marker that opens the block, drawn on the first line and replaced
    /// by its own width on the rest.
    marker: Option<Span>,
}

impl Prefix {
    fn width(&self) -> usize {
        total_width(&self.repeated) + self.marker.as_ref().map_or(0, span_width)
    }
}

fn span_width(span: &Span) -> usize {
    UnicodeWidthStr::width(span.text.as_str())
}

/// One wrappable unit: a maximal run of non-whitespace, plus the role of the
/// whitespace that separated it from the word before it.
///
/// A word is not a span and a span is not a word. `` `cargo test` `` is one
/// span holding two words; `` `code`, `` is two spans holding one. Treating
/// each span's words as separate units put a space wherever two spans met,
/// so wrapped prose read `inline code , a link , and more.` - punctuation
/// detached from the word it belongs to. Whitespace is the only place a line
/// may break, so the run is the unit, and the pieces inside it keep their
/// own roles.
#[derive(Clone)]
struct Word {
    gap: Role,
    pieces: Vec<(Role, String)>,
}

impl Word {
    fn width(&self) -> usize {
        self.pieces
            .iter()
            .map(|(_, text)| UnicodeWidthStr::width(text.as_str()))
            .sum()
    }

    fn push(&mut self, role: Role, text: &str) {
        if let Some((last_role, last_text)) = self.pieces.last_mut()
            && *last_role == role
        {
            last_text.push_str(text);
            return;
        }
        self.pieces.push((role, text.to_string()));
    }
}

/// Split the content into words, carrying the role of each separator.
fn tokenize(spans: &[Span]) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut current = Word {
        gap: Role::Plain,
        pieces: Vec::new(),
    };
    // A gap belongs to the word that follows it. The first word on a line
    // drops its own, which is what makes a wrap a wrap.
    let mut pending: Option<Role> = None;
    for span in spans {
        for run in runs(&span.text) {
            if run.starts_with(char::is_whitespace) {
                if !current.pieces.is_empty() {
                    words.push(std::mem::replace(
                        &mut current,
                        Word {
                            gap: Role::Plain,
                            pieces: Vec::new(),
                        },
                    ));
                }
                pending = Some(span.role);
                continue;
            }
            if current.pieces.is_empty()
                && let Some(role) = pending.take()
            {
                current.gap = role;
            }
            current.push(span.role, run);
        }
    }
    if !current.pieces.is_empty() {
        words.push(current);
    }
    words
}

/// A span's text as alternating runs of whitespace and non-whitespace, in
/// order. `split_whitespace` would do for the words alone, but it also throws
/// away where the separators were, which is the thing the caller needs.
fn runs(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let space = rest.starts_with(char::is_whitespace);
        let end = rest
            .char_indices()
            .find(|(_, ch)| ch.is_whitespace() != space)
            .map_or(rest.len(), |(i, _)| i);
        out.push(&rest[..end]);
        rest = &rest[end..];
    }
    out
}

/// Greedy word fill at `available` columns (after the indent). Words wider
/// than the line are hard-split.
fn fill(words: &[Word], available: usize) -> Vec<Vec<Word>> {
    let mut lines: Vec<Vec<Word>> = Vec::new();
    let mut line: Vec<Word> = Vec::new();
    let mut line_w = 0usize;
    for word in words {
        let word_w = word.width();
        if word_w == 0 {
            continue;
        }
        if word_w > available {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            for fragment in split_word(word, available) {
                lines.push(vec![fragment]);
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
        line.push(word.clone());
        line_w += join + word_w;
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Split one over-long word into fragments that each fit `width`, by
/// character width. A word can straddle roles, so the cut falls at the same
/// column in the pieces as in the text.
///
/// Every fragment keeps the original word's gap. Only the first of them can
/// land anywhere but the start of a line, and a line's first word never
/// reproduces its gap, so the rest never show it.
fn split_word(word: &Word, width: usize) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut current = Word {
        gap: word.gap,
        pieces: Vec::new(),
    };
    let mut cur_w = 0usize;
    for (role, text) in &word.pieces {
        // A cut between the parts of a grapheme cluster would leave half a
        // glyph on each row, so the cut falls between clusters.
        for cluster in text.graphemes(true) {
            let cluster_w = UnicodeWidthStr::width(cluster);
            if cur_w + cluster_w > width && !current.pieces.is_empty() {
                out.push(std::mem::replace(
                    &mut current,
                    Word {
                        gap: word.gap,
                        pieces: Vec::new(),
                    },
                ));
                cur_w = 0;
            }
            current.push(*role, cluster);
            cur_w += cluster_w;
        }
    }
    if !current.pieces.is_empty() {
        out.push(current);
    }
    out
}

/// Rebuild spans for one wrapped line: the prefix, then the words joined by
/// one space each. `first` draws the block's opening marker; the rest get
/// its width in spaces, so the text hangs in one column. The space carries the role of the whitespace it
/// stands for, so a multi-word run of inline code or math stays styled across
/// the gap instead of breaking into separately colored words.
fn render_line(prefix: &Prefix, words: &[Word], first: bool) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for span in &prefix.repeated {
        spans.push(span.clone());
    }
    if let Some(marker) = &prefix.marker {
        if first {
            spans.push(marker.clone());
        } else {
            push_span(&mut spans, Role::Plain, &" ".repeat(span_width(marker)));
        }
    }
    for (i, word) in words.iter().enumerate() {
        if i > 0 {
            push_span(&mut spans, word.gap, " ");
        }
        for (role, text) in &word.pieces {
            push_span(&mut spans, *role, text);
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::wrap_row;
    use crate::core::layout::Layout;
    use crate::core::md::render;
    use crate::core::model::{CalloutKind, Role, Span};

    #[test]
    fn a_tab_is_drawn_as_tab_width_columns() {
        // A tab-indented code block kept its indentation in the file and
        // lost it on screen, because nothing between the parser and the
        // painter could give a tab a cell.
        let doc = render("```\n\tindented\n```\n");
        let layout = Layout::build(&doc, 80, true, false, 4);
        let code = layout
            .rows
            .iter()
            .find(|r| r.fixed && !r.blank)
            .expect("the code row");
        assert_eq!(Layout::row_text(code), "    indented");
        let layout = Layout::build(&doc, 80, true, false, 2);
        let code = layout
            .rows
            .iter()
            .find(|r| r.fixed && !r.blank)
            .expect("the code row");
        assert_eq!(Layout::row_text(code), "  indented", "the configured width");
    }

    #[test]
    fn with_wrap_off_every_row_pans() {
        // A row that does not wrap is a row that pans; that is what `fixed`
        // means to the painter and the mouse. Prose is born unfixed and
        // becomes fixed when the view stops wrapping it.
        let doc = render("A paragraph of prose.\n\n```\ncode\n```\n");
        let wrapped = Layout::build(&doc, 80, true, false, 4);
        let prose = wrapped.rows.iter().find(|r| !r.blank && !r.fixed);
        assert!(prose.is_some(), "wrapped prose is not fixed");
        let unwrapped = Layout::build(&doc, 80, false, false, 4);
        assert!(
            unwrapped.rows.iter().filter(|r| !r.blank).all(|r| r.fixed),
            "with wrap off, every row pans"
        );
    }

    #[test]
    fn a_layout_at_one_or_no_columns_terminates() {
        // A pty starts at 0x0 and a split can be squeezed to one column. The
        // event loop refuses to draw at no columns at all, but the wrapper is
        // what would spin if it tried: an over-long word is split at the
        // column, and a column of zero would make no progress.
        let doc = render("# Title\n\nA paragraph long enough to need wrapping somewhere.\n");
        for width in [0usize, 1, 2] {
            let layout = Layout::build(&doc, width, true, false, 4);
            assert!(!layout.rows.is_empty(), "width {width}");
        }
    }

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
        let layout = Layout::build(&doc, 12, true, false, 4);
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
        let wide = Layout::build(&doc, 80, true, false, 4);
        let collapsed = Layout::build(&doc, 80, true, true, 4);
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
    fn punctuation_stays_against_the_word_it_follows() {
        // The row is `inline code, a link, and more.` as three spans. The
        // comma after a span used to be a word of its own, so wrapping
        // inserted a separator that the document never had.
        let spans = vec![
            Span::new(Role::InlineCode, "inline code"),
            Span::new(Role::Plain, ", a "),
            Span::new(Role::Link, "link"),
            Span::new(Role::Plain, ", and more."),
        ];
        assert_eq!(
            text(&wrap_row(&spans, 24)),
            vec!["inline code, a link, and", "more."]
        );
    }

    #[test]
    fn a_separator_inside_a_span_keeps_that_span_s_role() {
        // The space in `inline code` belongs to the code, not to the prose
        // around it, so a styled run stays one run across the gap.
        let spans = vec![
            Span::new(Role::InlineCode, "inline code"),
            Span::new(Role::Plain, " and more words to force a wrap"),
        ];
        let wrapped = wrap_row(&spans, 20);
        assert_eq!(wrapped[0][0].role, Role::InlineCode);
        assert_eq!(wrapped[0][0].text, "inline code");
    }

    #[test]
    fn a_word_that_straddles_two_roles_is_one_word() {
        // `**bold**tail` has no break opportunity in it. Treating each
        // span's words separately split it in two and joined them with a
        // space that is not in the source.
        let spans = vec![
            Span::new(Role::Strong, "bold"),
            Span::new(Role::Plain, "tail and then enough words to wrap"),
        ];
        let wrapped = wrap_row(&spans, 14);
        assert_eq!(text(&wrapped)[0], "boldtail and");
        assert_eq!(wrapped[0][0].role, Role::Strong);
        assert_eq!(wrapped[0][1].role, Role::Plain);
    }

    #[test]
    fn an_over_long_word_splits_at_the_column_across_its_roles() {
        let spans = vec![
            Span::new(Role::Strong, "aaaa"),
            Span::new(Role::Plain, "bbbb"),
        ];
        let wrapped = wrap_row(&spans, 3);
        assert_eq!(text(&wrapped), vec!["aaa", "abb", "bb"]);
        // The cut falls at the column, so the fragment holding the boundary
        // carries both roles.
        assert_eq!(wrapped[1][0].role, Role::Strong);
        assert_eq!(wrapped[1][1].role, Role::Plain);
    }

    #[test]
    fn a_wrapped_paragraph_invents_no_separator() {
        // End to end, against what the renderer actually produces.
        let doc = render("A line with `inline code`, a [link](x), and more.\n");
        let layout = Layout::build(&doc, 24, true, false, 4);
        let joined: String = layout
            .rows
            .iter()
            .map(Layout::row_text)
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(joined, "A line with inline code, a link, and more.");
    }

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
        // which name the block the whole row sits in, come along. Its width
        // does carry, so the continuation hangs under the item's text.
        let spans = vec![
            Span::new(Role::ListBullet, "• "),
            Span::new(Role::Plain, "one two three four"),
        ];
        let wrapped = wrap_row(&spans, 12);
        assert_eq!(text(&wrapped), vec!["• one two", "  three four"]);
        assert_eq!(wrapped[1][0].role, Role::Plain);
    }

    #[test]
    fn an_ordered_number_hangs_by_its_own_width() {
        let spans = vec![
            Span::new(Role::ListNumber, "10. "),
            Span::new(Role::Plain, "one two three four"),
        ];
        assert_eq!(
            text(&wrap_row(&spans, 14)),
            vec!["10. one two", "    three four"]
        );
    }

    #[test]
    fn a_task_checkbox_hangs_too() {
        let spans = vec![
            Span::new(Role::TaskList, "\u{2610} "),
            Span::new(Role::Plain, "one two three four"),
        ];
        assert_eq!(
            text(&wrap_row(&spans, 12)),
            vec!["\u{2610} one two", "  three four"]
        );
    }

    #[test]
    fn a_footnote_definition_hangs_under_its_number() {
        let spans = vec![
            Span::new(Role::FootnoteDef, "[1] "),
            Span::new(Role::Plain, "one two three four"),
        ];
        assert_eq!(
            text(&wrap_row(&spans, 14)),
            vec!["[1] one two", "    three four"]
        );
    }

    #[test]
    fn a_footnote_reference_in_prose_is_not_a_hanging_marker() {
        // The same `[1]`, but inside a sentence. Only the definition's copy
        // opens a block, which is why the two carry different roles.
        let spans = vec![
            Span::new(Role::Footnote, "[1] "),
            Span::new(Role::Plain, "one two three four"),
        ];
        assert_eq!(
            text(&wrap_row(&spans, 14)),
            vec!["[1] one two", "three four"]
        );
    }

    #[test]
    fn a_quoted_list_item_repeats_the_quote_and_hangs_under_the_bullet() {
        // Both kinds of marker at once: the quote comes along on every row,
        // the bullet does not, and its width still holds the column.
        let spans = vec![
            Span::new(Role::BlockQuote, "> "),
            Span::new(Role::ListBullet, "\u{2022} "),
            Span::new(Role::Plain, "one two three four"),
        ];
        assert_eq!(
            text(&wrap_row(&spans, 14)),
            vec!["> \u{2022} one two", ">   three four"]
        );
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
        let layout = Layout::build(&doc, 14, true, false, 4);
        assert!(layout.rows.len() > 1, "the quote has to have wrapped");
        assert_eq!(layout.display_row_for_logical(0), Some(0));
        for row in &layout.rows {
            assert_eq!(row.spans[0].role, Role::BlockQuote);
        }
    }
}

#[cfg(test)]
mod image_tests {
    use super::{ImagePlan, Layout, fit};
    use crate::core::md::render;
    use std::collections::HashMap;

    fn plan(cell: (u32, u32), max_rows: usize, sizes: &[(&str, (u32, u32))]) -> ImagePlan {
        ImagePlan {
            cell,
            max_rows,
            sizes: sizes
                .iter()
                .map(|(target, size)| ((*target).to_string(), *size))
                .collect::<HashMap<_, _>>(),
        }
    }

    #[test]
    fn a_picture_is_as_wide_as_it_is_and_as_tall_as_its_shape_says() {
        // 400x300 pixels in 10x20 cells: 40 columns, and 40 columns are 400
        // pixels wide, which at the picture's shape is 300 pixels tall, 15
        // rows.
        assert_eq!(fit(400, 300, (10, 20), 80, 50), Some((40, 15)));
        // Cut to the pane: 20 columns is 200 pixels, so 150 tall, 8 rows.
        assert_eq!(fit(400, 300, (10, 20), 20, 50), Some((19, 7)));
        // Cut to the rows: 6 rows is 120 pixels tall, so 160 wide, 16 columns.
        assert_eq!(fit(400, 300, (10, 20), 80, 6), Some((16, 6)));
        // A tiny picture still takes a cell.
        assert_eq!(fit(3, 3, (10, 20), 80, 50), Some((1, 1)));
        // Nothing to go on: no cell size, no pane, no picture.
        // Whatever the cell, a picture of any size is within two parts in a
        // hundred of its shape.
        for cell in [(8, 17), (9, 18), (10, 21), (12, 25), (16, 35)] {
            for (w, h) in [(640, 480), (480, 640), (1920, 1080), (500, 500)] {
                for width in [40, 55, 80, 120] {
                    let (cols, rows) = fit(w, h, cell, width, 30).unwrap();
                    assert!(cols <= width && rows <= 30);
                    let shape =
                        (cols as f64 * f64::from(cell.0)) / (rows as f64 * f64::from(cell.1));
                    let off = shape / (f64::from(w) / f64::from(h));
                    assert!(
                        (0.98..1.02).contains(&off),
                        "{w}x{h} {cell:?} {width}: {off}"
                    );
                }
            }
        }
        assert_eq!(fit(400, 300, (0, 20), 80, 50), None);
        assert_eq!(fit(400, 300, (10, 20), 0, 50), None);
        assert_eq!(fit(0, 300, (10, 20), 80, 50), None);
        assert_eq!(fit(400, 300, (10, 20), 80, 0), None);
    }

    #[test]
    fn rows_are_reserved_under_the_placeholder_and_nowhere_without_a_plan() {
        let doc = render("Before\n\n![cute cat](cat.png)\n\nAfter\n");
        let plain = Layout::build(&doc, 80, true, false, 4);
        assert!(plain.images.is_empty());
        let planned = Layout::build_with_images(
            &doc,
            80,
            true,
            false,
            4,
            Some(&plan((10, 20), 50, &[("cat.png", (400, 300))])),
        );
        assert_eq!(planned.rows.len(), plain.rows.len() + 15);
        assert_eq!(planned.images.len(), 1);
        let placement = &planned.images[0];
        assert_eq!(placement.target, "cat.png");
        assert_eq!((placement.cols, placement.rows), (40, 15));
        // The reserved rows follow the placeholder row, are empty, claim
        // its logical row and its source line, and do not wrap.
        let caption = placement.row - 1;
        assert!(
            planned.rows[caption]
                .spans
                .iter()
                .any(|span| span.text == "[image: cute cat]")
        );
        for row in &planned.rows[placement.row..placement.row + placement.rows] {
            assert!(row.spans.is_empty());
            assert!(row.fixed);
            assert!(!row.blank);
            assert_eq!(row.logical, planned.rows[caption].logical);
            assert_eq!(row.source_line, 3);
        }
        // The rows after the picture are the rows after the placeholder,
        // shifted: the display index of "After" moved by the reservation.
        let after_logical = doc
            .rows
            .iter()
            .position(|row| row.spans.iter().any(|span| span.text == "After"))
            .unwrap();
        assert_eq!(
            planned.display_row_for_logical(after_logical),
            plain
                .display_row_for_logical(after_logical)
                .map(|row| row + 15)
        );
    }

    #[test]
    fn a_picture_the_plan_does_not_know_stays_a_placeholder() {
        let doc = render("![a](missing.png) and ![b](https://x.y/c.png)\n");
        let planned = Layout::build_with_images(
            &doc,
            80,
            true,
            false,
            4,
            Some(&plan((10, 20), 50, &[("other.png", (10, 10))])),
        );
        assert!(planned.images.is_empty());
        assert_eq!(
            planned.rows.len(),
            Layout::build(&doc, 80, true, false, 4).rows.len()
        );
    }

    #[test]
    fn two_pictures_in_one_paragraph_are_reserved_in_order() {
        let doc = render("![a](a.png) then ![b](b.png)\n");
        let planned = Layout::build_with_images(
            &doc,
            80,
            true,
            false,
            4,
            Some(&plan(
                (10, 20),
                50,
                &[("a.png", (100, 100)), ("b.png", (200, 100))],
            )),
        );
        assert_eq!(planned.images.len(), 2);
        assert_eq!(planned.images[0].target, "a.png");
        assert_eq!((planned.images[0].cols, planned.images[0].rows), (10, 5));
        assert_eq!(planned.images[1].target, "b.png");
        assert_eq!((planned.images[1].cols, planned.images[1].rows), (20, 5));
        assert_eq!(planned.images[1].row, planned.images[0].row + 5);
    }
}

#[cfg(test)]
mod cluster_tests {
    use super::Layout;
    use crate::core::md::render;
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";

    #[test]
    fn an_overlong_word_breaks_between_clusters() {
        // Three families: one word, six columns, fifteen characters. At
        // four columns it breaks after the second family, never inside one.
        let doc = render(&format!("{FAMILY}{FAMILY}{FAMILY}\n"));
        let layout = Layout::build(&doc, 4, true, false, 4);
        let texts: Vec<String> = layout
            .rows
            .iter()
            .filter(|row| !row.blank)
            .map(Layout::row_text)
            .collect();
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert_eq!(texts[0].graphemes(true).count(), 2);
        assert_eq!(UnicodeWidthStr::width(texts[0].as_str()), 4);
        assert_eq!(texts[1].graphemes(true).count(), 1);
        assert_eq!(texts[1], FAMILY);
    }
}

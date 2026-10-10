//! Markdown parsing and rendering to role-tagged rows.
//!
//! The parse comes from comrak, which hands us a tree of nodes with source
//! positions. We walk that tree into [`RenderedDoc`]: a list of display rows,
//! each made of [`Span`]s tagged with a semantic [`Role`], plus the heading
//! index. Nothing here touches a terminal; the UI layer resolves roles to
//! styles.

use comrak::nodes::{ListType, NodeValue};
use comrak::{Arena, Node, Options, parse_document};

use crate::core::model::{HeadingEntry, RenderedDoc, Role, Row, Span};

/// Parse and render a markdown document.
pub fn render(text: &str) -> RenderedDoc {
    let arena = Arena::new();
    let options = Options::default();
    let root = parse_document(&arena, text, &options);

    let mut ctx = Ctx::default();
    render_blocks(root, &mut ctx, 0);
    ctx.trim_trailing_blanks();

    RenderedDoc {
        rows: ctx.rows,
        headings: ctx.headings,
        total_source_lines: text.lines().count(),
    }
}

/// The kinds of block we know how to render. Classifying first keeps the
/// RefCell borrow of a node's data short so iterating its children is clean.
enum Kind {
    Heading { level: u8 },
    Paragraph,
    List,
    CodeBlock { literal: String },
    BlockQuote,
    ThematicBreak,
    HtmlBlock { literal: String },
    Other,
}

fn classify(value: &NodeValue) -> Kind {
    match value {
        NodeValue::Heading(h) => Kind::Heading { level: h.level },
        NodeValue::Paragraph => Kind::Paragraph,
        NodeValue::List(_) => Kind::List,
        NodeValue::CodeBlock(cb) => Kind::CodeBlock {
            literal: cb.literal.clone(),
        },
        NodeValue::BlockQuote => Kind::BlockQuote,
        NodeValue::ThematicBreak => Kind::ThematicBreak,
        NodeValue::HtmlBlock(hb) => Kind::HtmlBlock {
            literal: hb.literal.clone(),
        },
        _ => Kind::Other,
    }
}

fn source_line(node: Node) -> usize {
    node.data().sourcepos.start.line
}

fn render_blocks(node: Node, ctx: &mut Ctx, indent: usize) {
    for child in node.children() {
        render_one(child, ctx, indent);
    }
}

fn render_one(child: Node, ctx: &mut Ctx, indent: usize) {
    let (kind, line) = {
        let data = child.data();
        (classify(&data.value), data.sourcepos.start.line)
    };
    match kind {
        Kind::Heading { level } => {
            ctx.ensure_blank();
            let text = child.collect_text();
            let row_index = ctx.rows.len();
            ctx.push_row(vec![Span::new(Role::Heading(level), text.clone())], line);
            ctx.headings.push(HeadingEntry {
                level,
                text,
                source_line: line,
                row_index,
            });
        }
        Kind::Paragraph => render_paragraph(child, ctx, indent, None),
        Kind::List => render_list(child, ctx, indent),
        Kind::CodeBlock { literal } => {
            ctx.ensure_blank();
            for (i, code_line) in split_code_literal(&literal).iter().enumerate() {
                ctx.push_row(
                    vec![Span::new(Role::CodeBlock, code_line.clone())],
                    line + i,
                );
            }
        }
        Kind::BlockQuote => {
            ctx.ensure_blank();
            ctx.prelude.push(Span::new(Role::BlockQuote, "> "));
            render_blocks(child, ctx, indent);
            ctx.prelude.pop();
        }
        Kind::ThematicBreak => {
            ctx.ensure_blank();
            ctx.push_row(vec![Span::new(Role::ThematicBreak, "─".repeat(120))], line);
        }
        Kind::HtmlBlock { literal } => {
            ctx.ensure_blank();
            for (i, html_line) in split_code_literal(&literal).iter().enumerate() {
                ctx.push_row(
                    vec![Span::new(Role::CodeBlock, html_line.clone())],
                    line + i,
                );
            }
        }
        Kind::Other => {}
    }
}

/// Render a paragraph's inline content into one or more rows. `first_prefix`,
/// when present, is prepended to the first row only (used for list markers).
fn render_paragraph(node: Node, ctx: &mut Ctx, indent: usize, first_prefix: Option<Span>) {
    ctx.ensure_blank();
    let line = source_line(node);
    let mut builder = LineBuilder::new(ctx, line, indent, first_prefix);
    let mut stack = Vec::new();
    for child in node.children() {
        inline(child, &mut builder, &mut stack);
    }
    builder.finish();
}

fn render_list(node: Node, ctx: &mut Ctx, indent: usize) {
    let (ordered, start, tight) = {
        let data = node.data();
        match &data.value {
            NodeValue::List(list) => (list.list_type == ListType::Ordered, list.start, list.tight),
            _ => return,
        }
    };
    ctx.ensure_blank();
    let items: Vec<Node> = node.children().collect();
    for (i, item) in items.into_iter().enumerate() {
        if !tight && i > 0 {
            ctx.ensure_blank();
        }
        let (role, text) = if ordered {
            (Role::ListNumber, format!("{}. ", start + i))
        } else {
            (Role::ListBullet, "• ".to_string())
        };
        render_item(item, ctx, indent, Span::new(role, text));
    }
}

fn render_item(item: Node, ctx: &mut Ctx, indent: usize, marker: Span) {
    let marker_width = marker.text.chars().count();
    ctx.spacing_off += 1;
    let mut first_row_done = false;
    for child in item.children() {
        let is_paragraph = {
            let data = child.data();
            matches!(data.value, NodeValue::Paragraph)
        };
        if is_paragraph {
            let prefix = if first_row_done {
                None
            } else {
                Some(marker.clone())
            };
            render_paragraph(child, ctx, indent, prefix);
        } else {
            render_one(child, ctx, indent + marker_width);
        }
        first_row_done = true;
    }
    ctx.spacing_off -= 1;
}

fn inline(node: Node, builder: &mut LineBuilder, stack: &mut Vec<Role>) {
    let data = node.data();
    let value = &data.value;
    match value {
        NodeValue::Text(t) => {
            builder.push(combined_role(stack), t.as_ref());
            return;
        }
        NodeValue::Code(c) => {
            builder.push(Role::InlineCode, &c.literal);
            return;
        }
        NodeValue::Image(_) => {
            let alt = node.collect_text();
            let text = if alt.is_empty() {
                "[image]".to_string()
            } else {
                format!("[image: {alt}]")
            };
            builder.push(Role::ImagePlaceholder, &text);
            return;
        }
        NodeValue::Emph => stack.push(Role::Emphasis),
        NodeValue::Strong => stack.push(Role::Strong),
        NodeValue::Link(_) => stack.push(Role::Link),
        NodeValue::SoftBreak | NodeValue::LineBreak => {
            builder.break_row();
            return;
        }
        _ => return,
    }
    for child in node.children() {
        inline(child, builder, stack);
    }
    stack.pop();
}

/// A single role for the current leaf text, given the stack of active inline
/// styles. Strong wins over emphasis, which wins over link.
fn combined_role(stack: &[Role]) -> Role {
    for role in stack.iter().rev() {
        match role {
            Role::Strong => return Role::Strong,
            Role::Emphasis => return Role::Emphasis,
            Role::Link => return Role::Link,
            _ => {}
        }
    }
    Role::Plain
}

/// Accumulates the spans of the line currently being built and pushes
/// completed rows into the context.
struct LineBuilder<'a> {
    ctx: &'a mut Ctx,
    line: usize,
    indent: usize,
    first_prefix: Option<Span>,
    spans: Vec<Span>,
}

impl<'a> LineBuilder<'a> {
    fn new(ctx: &'a mut Ctx, line: usize, indent: usize, first_prefix: Option<Span>) -> Self {
        Self {
            ctx,
            line,
            indent,
            first_prefix,
            spans: Vec::new(),
        }
    }

    fn push(&mut self, role: Role, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.spans.last_mut()
            && last.role == role
        {
            last.text.push_str(text);
            return;
        }
        self.spans.push(Span::new(role, text));
    }

    /// End the current row at a hard or soft line break.
    fn break_row(&mut self) {
        if !self.spans.is_empty() {
            self.emit_row();
        }
    }

    fn emit_row(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        if let Some(prefix) = self.first_prefix.take() {
            spans.insert(0, prefix);
        }
        if self.indent > 0 && !spans.is_empty() {
            spans.insert(0, Span::new(Role::Plain, " ".repeat(self.indent)));
        }
        if !spans.is_empty() {
            self.ctx.push_row(spans, self.line);
        }
    }

    fn finish(mut self) {
        if !self.spans.is_empty() {
            self.emit_row();
        }
    }
}

#[derive(Default)]
struct Ctx {
    rows: Vec<Row>,
    headings: Vec<HeadingEntry>,
    /// Spans prepended to every row pushed while active (blockquote markers).
    prelude: Vec<Span>,
    /// While > 0, blank-row inserts are suppressed (inside list items).
    spacing_off: u32,
}

impl Ctx {
    fn push_row(&mut self, mut spans: Vec<Span>, line: usize) {
        if !self.prelude.is_empty() {
            let mut all = self.prelude.clone();
            all.append(&mut spans);
            spans = all;
        }
        let blank = self.spans_are_blank(&spans);
        self.rows.push(Row {
            spans,
            source_line: line,
            blank,
        });
    }

    /// A row is blank for spacing purposes when it has no content beyond the
    /// blockquote markers we prepend.
    fn spans_are_blank(&self, spans: &[Span]) -> bool {
        spans.iter().all(|span| span.role == Role::BlockQuote)
    }

    fn is_last_blank(&self) -> bool {
        self.rows.last().is_some_and(|row| row.blank)
    }

    fn ensure_blank(&mut self) {
        if self.spacing_off == 0 && !self.rows.is_empty() && !self.is_last_blank() {
            let line = self.rows.last().map_or(1, |row| row.source_line);
            self.rows.push(Row {
                spans: self.prelude.clone(),
                source_line: line,
                blank: true,
            });
        }
    }

    fn trim_trailing_blanks(&mut self) {
        while self.rows.last().is_some_and(|row| row.blank) {
            self.rows.pop();
        }
    }
}

/// Split a code block's literal into its lines, dropping the trailing newline
/// artifact and any CR from CRLF sources.
fn split_code_literal(literal: &str) -> Vec<String> {
    let mut out: Vec<String> = literal
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect();
    if out.last().is_some_and(|line| line.is_empty()) {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::render;
    use crate::core::model::Role;

    fn plain_rows(doc: &crate::core::model::RenderedDoc) -> Vec<String> {
        doc.rows
            .iter()
            .map(|row| {
                row.spans
                    .iter()
                    .map(|span| span.text.as_str())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn heading_index_has_levels_text_and_source_lines() {
        let doc = render("# One\n\n## Two\n\nA paragraph.\n");
        assert_eq!(doc.headings.len(), 2);
        assert_eq!(doc.headings[0].level, 1);
        assert_eq!(doc.headings[0].text, "One");
        assert_eq!(doc.headings[0].source_line, 1);
        assert_eq!(doc.headings[1].level, 2);
        assert_eq!(doc.headings[1].text, "Two");
        assert_eq!(doc.headings[1].source_line, 3);
        assert_eq!(doc.headings[0].row_index, 0);
        assert_eq!(doc.headings[1].row_index, 2);
    }

    #[test]
    fn paragraph_soft_break_makes_two_rows() {
        let doc = render("line one\nline two\n");
        let rows = plain_rows(&doc);
        assert_eq!(rows, vec!["line one", "line two"]);
    }

    #[test]
    fn blank_lines_separate_blocks() {
        let doc = render("# H\n\nparagraph\n");
        let rows = plain_rows(&doc);
        assert_eq!(rows, vec!["H", "", "paragraph"]);
    }

    #[test]
    fn strong_and_emphasis_roles_attach_to_text() {
        let doc = render("**strong** and *emph*\n");
        let row = &doc.rows[0];
        let strong = row
            .spans
            .iter()
            .find(|s| s.role == Role::Strong)
            .expect("strong span");
        assert_eq!(strong.text, "strong");
        let emph = row
            .spans
            .iter()
            .find(|s| s.role == Role::Emphasis)
            .expect("emphasis span");
        assert_eq!(emph.text, "emph");
    }

    #[test]
    fn fenced_and_indented_code_produce_code_rows() {
        let doc = render("```rust\nfn main() {}\n```\n\n    indented\n");
        let expected: Vec<(String, Role)> = vec![
            ("fn main() {}".into(), Role::CodeBlock),
            ("indented".into(), Role::CodeBlock),
        ];
        let actual: Vec<(String, Role)> = doc
            .rows
            .iter()
            .flat_map(|row| row.spans.iter().map(|s| (s.text.clone(), s.role)))
            .filter(|(_, role)| *role == Role::CodeBlock)
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn ordered_list_numbers_and_nested_bullets() {
        let doc = render("1. first\n2. second\n   - nested\n");
        let rows = plain_rows(&doc);
        assert_eq!(rows, vec!["1. first", "2. second", "   • nested"]);
    }

    #[test]
    fn blockquote_prefixes_every_row() {
        let doc = render("> quote\n>\n> more\n");
        let rows = plain_rows(&doc);
        assert_eq!(rows, vec!["> quote", "> ", "> more"]);
    }

    #[test]
    fn nested_blockquotes_stack_markers() {
        let doc = render("> outer\n> > inner\n");
        let rows = plain_rows(&doc);
        assert_eq!(rows.last().map(String::as_str), Some("> > inner"));
    }

    #[test]
    fn image_renders_as_placeholder_with_alt() {
        let doc = render("![cute cat](cat.png)\n");
        let row = &doc.rows[0];
        assert!(
            row.spans
                .iter()
                .any(|s| s.role == Role::ImagePlaceholder && s.text == "[image: cute cat]")
        );
    }

    #[test]
    fn thematic_break_is_a_rule() {
        let doc = render("---\n");
        assert!(
            doc.rows[0]
                .spans
                .iter()
                .any(|s| s.role == Role::ThematicBreak)
        );
    }

    #[test]
    fn inline_code_gets_its_own_role() {
        let doc = render("run `cargo test` now\n");
        let row = &doc.rows[0];
        assert!(
            row.spans
                .iter()
                .any(|s| s.role == Role::InlineCode && s.text == "cargo test")
        );
    }

    #[test]
    fn heading_index_text_strips_inline_markup() {
        let doc = render("## **Bold** and *italic* heading\n");
        assert_eq!(doc.headings[0].text, "Bold and italic heading");
        assert_eq!(doc.headings[0].level, 2);
    }

    #[test]
    fn empty_document_renders_no_rows() {
        let doc = render("");
        assert!(doc.rows.is_empty());
        assert!(doc.headings.is_empty());
        assert_eq!(doc.total_source_lines, 0);
    }
}

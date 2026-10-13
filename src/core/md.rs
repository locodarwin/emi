//! Markdown parsing and rendering to role-tagged rows.
//!
//! The parse comes from comrak, which hands us a tree of nodes with source
//! positions. We walk that tree into [`RenderedDoc`]: a list of display rows,
//! each made of [`Span`]s tagged with a semantic [`Role`], plus the heading
//! index and the stored source lines. Nothing here touches a terminal; the UI
//! layer resolves roles to styles and applies soft wrapping on top.

use std::path::{Path, PathBuf};

use comrak::nodes::{AlertType, ListType, NodeValue, TableAlignment};
use comrak::{Arena, Node, Options, parse_document};
use unicode_width::UnicodeWidthStr;

use crate::core::links::{self, Resolution};
use crate::core::model::push_span;
use crate::core::model::{
    CalloutKind, FootnoteEntry, HeadingEntry, ImageEntry, LinkEntry, RenderedDoc, Role, Row, Span,
};
use crate::core::syntax;

/// Where an `![[embed]]` directive looks for the document it transcludes.
///
/// Resolution is `links::resolve`, the same rules `L` follows: a sibling
/// `.md` first, then the first file in the tree whose stem matches. Without
/// one of these - the editor's source view, a test over a bare string - an
/// embed directive is left on the page as the text the author wrote, which
/// is also what emi did before embeds existed.
#[derive(Debug, Clone)]
pub struct Embeds {
    /// The file being rendered. A target resolves relative to its directory.
    pub current: PathBuf,
    /// The tree searched for a bare wikilink name.
    pub root: PathBuf,
}

/// How many embeds deep an expansion may go before it stops.
///
/// A cap as well as the cycle guard, because a chain that never repeats a
/// file can still be arbitrarily long, and a document that pulls in four
/// levels of other documents has stopped being the document you opened.
pub(crate) const MAX_EMBED_DEPTH: usize = 4;

/// Parse and render a markdown document, with no embed resolution.
pub fn render(text: &str) -> RenderedDoc {
    render_in(text, None)
}

/// Parse and render a markdown document, expanding `![[embed]]` directives
/// against `embeds`.
pub fn render_in(text: &str, embeds: Option<Embeds>) -> RenderedDoc {
    let arena = Arena::new();
    let options = options();
    let root = parse_document(&arena, text, &options);

    let mut ctx = Ctx {
        embed_stack: embeds
            .as_ref()
            .map(|e| vec![embed_key(&e.current)])
            .unwrap_or_default(),
        embeds,
        ..Ctx::default()
    };
    render_blocks(root, &mut ctx, 0);
    ctx.trim_trailing_blanks();

    let mut links = Vec::new();
    collect_links(root, &mut links);

    RenderedDoc {
        rows: ctx.rows,
        headings: ctx.headings,
        links,
        total_source_lines: count_source_lines(text),
        source_lines: source_lines(text),
        has_frontmatter: ctx.has_frontmatter,
        footnotes: ctx.footnotes,
        images: ctx.images,
    }
}

/// comrak options for emi's reading dialect: CommonMark plus the GFM
/// extensions we render (tables, task lists, strikethrough, autolinks,
/// alerts), a leading `---` YAML frontmatter block, and Obsidian-style
/// `[[wikilinks]]` (`[[target|display]]`).
pub(crate) fn options() -> Options<'static> {
    let mut options = Options::default();
    options.extension.strikethrough = true;
    options.extension.table = true;
    options.extension.tasklist = true;
    options.extension.autolink = true;
    // Milestone 6 task 1. Without this a `> [!NOTE]` is an ordinary
    // blockquote whose first line reads literally `[!NOTE]`, which is what
    // emi showed through milestone 5. `multiline_block_quotes` stays off, so
    // `NodeAlert::multiline` is never set.
    options.extension.alerts = true;
    // Milestone 6 task 4. comrak follows pandoc's heuristic for a single
    // `$`: a space may not follow the opener or appear inside the span, and
    // a digit may not follow the closer. Prose about money therefore
    // survives - "$5 to $10" holds a space and "$5-$10" closes before a
    // digit, so both stay text. What does not survive is a shell variable
    // written bare in prose: "$HOME/$USER" becomes a math span reading
    // `HOME/`. The escape is `\$`, and a path belongs in backticks anyway.
    // `math_code` (``$`x`$``) and `math_latex` (`\(x\)`) stay off: neither
    // is in the feature set, and each would claim more punctuation.
    options.extension.math_dollars = true;
    // Milestone 6 task 3. comrak moves every definition to the end of the
    // document in order of first reference, whatever order they were
    // written in, which is where the feature set wants them. It also drops a
    // definition nothing refers to, so `[^spare]: text` disappears from the
    // page entirely; a test locks that, and it is a diagnostics candidate
    // rather than something to paper over here.
    options.extension.footnotes = true;
    options.extension.front_matter_delimiter = Some("---".to_string());
    options.extension.wikilinks_title_after_pipe = true;
    options
}

/// The bar drawn down the left of a callout, in place of a blockquote's `> `.
///
/// A solid half-block rather than a glyph for the kind: `▌` is one cell wide
/// in every font that has it at all, while the icons that would say "warning"
/// are in the ranges terminals disagree about the width of, and wide-character
/// column math is a known-weak area until milestone 7 gets to it. The kind is
/// said in words on the title row, where a reader can actually read it.
const CALLOUT_BAR: &str = "▌ ";

fn callout_kind(alert: AlertType) -> CalloutKind {
    match alert {
        AlertType::Note => CalloutKind::Note,
        AlertType::Tip => CalloutKind::Tip,
        AlertType::Important => CalloutKind::Important,
        AlertType::Warning => CalloutKind::Warning,
        AlertType::Caution => CalloutKind::Caution,
    }
}

/// Walk the whole tree collecting links in document order. CommonMark links,
/// autolinks and wikilinks all count; images are not followable so they are
/// skipped.
fn collect_links(node: Node, out: &mut Vec<LinkEntry>) {
    let target = match &node.data().value {
        NodeValue::Link(link) => Some(link.url.clone()),
        NodeValue::WikiLink(wiki) => Some(wiki.url.clone()),
        _ => None,
    };
    if let Some(target) = target
        && !target.is_empty()
    {
        out.push(LinkEntry {
            text: node.collect_text(),
            target,
            source_line: node.data().sourcepos.start.line,
        });
    }
    for child in node.children() {
        collect_links(child, out);
    }
}

/// The stored bytes, one entry per source line. Search and diagnostics match
/// against these so reported line numbers refer to the file, never to wrapped
/// display rows.
fn source_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect()
}

fn count_source_lines(text: &str) -> usize {
    text.lines().count()
}

/// The kinds of block we know how to render. Classifying first keeps the
/// RefCell borrow of a node's data short so iterating its children is clean.
enum Kind {
    Heading {
        level: u8,
    },
    Paragraph,
    List,
    CodeBlock {
        literal: String,
        fenced: bool,
        /// The fence's info string, which names the language when it names
        /// anything.
        info: String,
    },
    BlockQuote,
    Callout {
        kind: CalloutKind,
        title: String,
    },
    ThematicBreak,
    HtmlBlock {
        literal: String,
    },
    Table,
    FrontMatter {
        literal: String,
    },
    FootnoteDefinition {
        name: String,
    },
    Other,
}

fn classify(value: &NodeValue) -> Kind {
    match value {
        NodeValue::Heading(h) => Kind::Heading { level: h.level },
        NodeValue::Paragraph => Kind::Paragraph,
        NodeValue::List(_) => Kind::List,
        NodeValue::CodeBlock(cb) => Kind::CodeBlock {
            literal: cb.literal.clone(),
            fenced: cb.fenced,
            info: cb.info.clone(),
        },
        NodeValue::BlockQuote => Kind::BlockQuote,
        NodeValue::Alert(alert) => Kind::Callout {
            kind: callout_kind(alert.alert_type),
            // `> [!NOTE] Read this first` overrides the title; without an
            // override the kind's own name is the title.
            title: alert
                .title
                .clone()
                .unwrap_or_else(|| callout_kind(alert.alert_type).title().to_string()),
        },
        NodeValue::ThematicBreak => Kind::ThematicBreak,
        NodeValue::HtmlBlock(hb) => Kind::HtmlBlock {
            literal: hb.literal.clone(),
        },
        NodeValue::Table(_) => Kind::Table,
        NodeValue::FrontMatter(fm) => Kind::FrontMatter {
            literal: fm.clone(),
        },
        NodeValue::FootnoteDefinition(def) => Kind::FootnoteDefinition {
            name: def.name.clone(),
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
            // The marks go on the page (milestone 18): a heading's level
            // is something the reader should see without the outline, and
            // bold and colour are all a terminal may not make much of.
            // The outline entry below keeps the bare text.
            let marks = format!("{} ", "#".repeat(level as usize));
            ctx.push_row(
                vec![
                    Span::new(Role::Heading(level), marks),
                    Span::new(Role::Heading(level), text.clone()),
                ],
                line,
            );
            ctx.headings.push(HeadingEntry {
                level,
                text,
                source_line: line,
                row_index,
            });
        }
        Kind::Paragraph => match embed_target(child) {
            Some(target) => render_embed(ctx, &target, line),
            None => match display_math(child) {
                Some(literal) => {
                    ctx.ensure_blank();
                    // Fixed rows, like a code block: a formula broken at a word
                    // boundary is a different formula, so display math pans
                    // horizontally rather than wrapping.
                    let (lines, offset) = math_lines(&literal);
                    for (i, math_line) in lines.iter().enumerate() {
                        ctx.push_row_fixed(
                            vec![Span::new(Role::Math, math_line.clone())],
                            line + offset + i,
                        );
                    }
                }
                None => render_paragraph(child, ctx, indent, None),
            },
        },
        Kind::List => render_list(child, ctx, indent),
        Kind::CodeBlock {
            literal,
            fenced,
            info,
        } => {
            ctx.ensure_blank();
            // A fenced block's content starts on the line after the opening
            // fence; an indented block's content starts on its first line.
            let content_start = line + usize::from(fenced);
            let code = split_code_literal(&literal);
            // An indented block has no info string to name a language with,
            // and a fence naming one emi does not know keeps the plain look
            // rather than guessing.
            let painted = syntax::language(&info).map(|lang| syntax::highlight(lang, &code));
            for (i, code_line) in code.iter().enumerate() {
                let spans = match &painted {
                    Some(lines) => lines[i].clone(),
                    None => vec![Span::new(Role::CodeBlock, code_line.clone())],
                };
                ctx.push_row_fixed(spans, content_start + i);
            }
        }
        Kind::BlockQuote => {
            ctx.ensure_blank();
            ctx.prelude.push(Span::new(Role::BlockQuote, "> "));
            render_blocks(child, ctx, indent);
            ctx.prelude.pop();
        }
        Kind::Callout { kind, title } => {
            ctx.ensure_blank();
            ctx.prelude
                .push(Span::new(Role::Callout(kind), CALLOUT_BAR));
            // The title row carries the bar like every other row in the
            // block, because `push_row` prepends the prelude. It is pushed
            // before the children so a callout always announces itself, even
            // when it holds nothing else.
            ctx.push_row(vec![Span::new(Role::CalloutTitle(kind), title)], line);
            ctx.suppress_one_blank = true;
            render_blocks(child, ctx, indent);
            // Cleared rather than left to the next block: a callout with no
            // body never consumes it, and it would then eat the spacer that
            // separates the callout from whatever follows.
            ctx.suppress_one_blank = false;
            ctx.prelude.pop();
        }
        Kind::ThematicBreak => {
            ctx.ensure_blank();
            ctx.push_row_fixed(vec![Span::new(Role::ThematicBreak, "─".repeat(120))], line);
        }
        Kind::HtmlBlock { literal } => {
            ctx.ensure_blank();
            for (i, html_line) in split_code_literal(&literal).iter().enumerate() {
                ctx.push_row_fixed(
                    vec![Span::new(Role::CodeBlock, html_line.clone())],
                    line + i,
                );
            }
        }
        Kind::Table => {
            ctx.ensure_blank();
            render_table(child, ctx);
        }
        Kind::FrontMatter { literal } => {
            ctx.has_frontmatter = true;
            ctx.ensure_blank();
            let lines = frontmatter_lines(&literal);
            if lines.is_empty() {
                ctx.push_row_fixed(vec![Span::new(Role::Frontmatter, String::new())], 2);
            } else {
                for (i, fm_line) in lines.iter().enumerate() {
                    ctx.push_row_fixed(vec![Span::new(Role::Frontmatter, fm_line.clone())], 2 + i);
                }
            }
        }
        Kind::FootnoteDefinition { name } => render_footnote(child, ctx, &name, line),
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
    // A list at the top level sits in from the margin (milestone 18); a
    // nested one hangs under its parent's text, which has moved already.
    let indent = if ctx.list_depth == 0 {
        indent + LIST_INDENT
    } else {
        indent
    };
    ctx.list_depth += 1;
    let items: Vec<Node> = node.children().collect();
    for (i, item) in items.into_iter().enumerate() {
        if !tight && i > 0 {
            ctx.ensure_blank();
        }
        let marker = item_marker(&item, ordered, start + i);
        render_item(item, ctx, indent, marker, tight);
    }
    ctx.list_depth -= 1;
}

/// The columns a top-level list sits in from the margin, so a list reads
/// as a list beside the prose around it.
const LIST_INDENT: usize = 2;

/// The marker span for a list item: a checkbox for task items, a number for
/// ordered lists, a bullet otherwise.
fn item_marker(item: &Node, ordered: bool, number: usize) -> Span {
    match &item.data().value {
        NodeValue::TaskItem(nti) => {
            let checked = nti.symbol.is_some();
            let text = if checked { "☑ " } else { "☐ " };
            Span::new(Role::TaskList, text)
        }
        _ if ordered => Span::new(Role::ListNumber, format!("{number}. ")),
        _ => Span::new(Role::ListBullet, "• "),
    }
}

/// The gutter drawn down the left of embedded content, so a reader can see
/// where another document starts and stops. Obsidian draws a box; a terminal
/// has one column to spend and this is it.
const EMBED_BAR: &str = "\u{250a} ";

/// The identity of a file for the cycle guard: its canonical path when the
/// filesystem will give one, and the path as written when it will not.
fn embed_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The target of an embed directive, when this paragraph is one.
///
/// An embed is a paragraph holding nothing but `![[target]]`. comrak does
/// not parse the syntax at all - it arrives as plain text - so emi matches
/// it here, and only on a paragraph of its own: transcluding a document into
/// the middle of a sentence is not a thing a document can mean. `![[a|b]]`
/// keeps `a`; the alias sizes an image in Obsidian and says nothing here.
fn embed_target(node: Node) -> Option<String> {
    embed_directive(&node.collect_text())
}

/// The target an `![[embed]]` directive names, given the whole of the text
/// that is meant to be the directive and nothing else.
///
/// Shared with the exporter, which matches the same syntax against a source
/// line rather than against a paragraph's text. One syntax, one matcher: a
/// second spelling of this would be a second dialect.
pub(crate) fn embed_directive(text: &str) -> Option<String> {
    let inner = text.trim().strip_prefix("![[")?.strip_suffix("]]")?;
    let target = inner.split('|').next().unwrap_or("").trim();
    if target.is_empty() {
        return None;
    }
    Some(target.to_string())
}

/// Expand one embed directive in place, or say why it could not be.
///
/// `line` is the directive's own source line, and every row the expansion
/// produces claims it: those rows come from another file, and this is the
/// only line in this one they can point at. The gutter goes on through the
/// prelude, the same mechanism a blockquote's `> ` uses, so it survives soft
/// wrapping and nesting.
fn render_embed(ctx: &mut Ctx, target: &str, line: usize) {
    let Some(embeds) = ctx.embeds.clone() else {
        // No file context: leave the directive as the author wrote it, which
        // is what the editor's source view and a bare-string render want. It
        // is still a paragraph, so it still takes a spacer.
        ctx.ensure_blank();
        ctx.push_row(vec![Span::new(Role::Plain, format!("![[{target}]]"))], line);
        return;
    };
    if ctx.embed_stack.len() > MAX_EMBED_DEPTH {
        ctx.note_embed(line, format!("embed too deep: {target}"));
        return;
    }
    let path = match links::resolve(&embeds.current, &embeds.root, target) {
        Resolution::Existing(path) => path,
        _ => {
            ctx.note_embed(line, format!("embed not found: {target}"));
            return;
        }
    };
    let key = embed_key(&path);
    if ctx.embed_stack.contains(&key) {
        ctx.note_embed(line, format!("embed would repeat itself: {target}"));
        return;
    }
    let Ok(text) = std::fs::read_to_string(&path) else {
        ctx.note_embed(line, format!("embed cannot be read: {target}"));
        return;
    };

    let arena = Arena::new();
    let options = options();
    let root = parse_document(&arena, &text, &options);
    let section = target.split_once('#').map(|(_, heading)| heading.trim());
    let blocks = match section {
        Some(heading) => match heading_section(root, heading) {
            Some(blocks) => blocks,
            None => {
                ctx.note_embed(line, format!("embed has no heading: {target}"));
                return;
            }
        },
        None => root.children().collect(),
    };

    ctx.ensure_blank();
    let outer_embeds = ctx.embeds.replace(Embeds {
        current: path,
        root: embeds.root,
    });
    let outer_line = ctx.line_override.replace(line);
    ctx.embed_stack.push(key);
    ctx.prelude.push(Span::new(Role::Embed, EMBED_BAR));
    for block in blocks {
        render_one(block, ctx, 0);
    }
    // The embedded document's own trailing spacers are not spacers in this
    // one: they would sit inside the gutter and read as an empty tail.
    ctx.trim_trailing_blanks();
    ctx.prelude.pop();
    ctx.embed_stack.pop();
    ctx.line_override = outer_line;
    ctx.embeds = outer_embeds;
}

/// The blocks under the heading whose text matches `wanted`, up to the next
/// heading at the same level or above.
///
/// The heading itself comes along: `![[note#Setup]]` embedding only the body
/// of Setup would leave the reader without the thing they named. Matching is
/// case-insensitive on the heading's text with its inline markup stripped,
/// which is what the outline shows.
fn heading_section<'a>(root: Node<'a>, wanted: &str) -> Option<Vec<Node<'a>>> {
    let mut out: Vec<Node<'a>> = Vec::new();
    let mut level = None;
    for child in root.children() {
        let heading = match &child.data().value {
            NodeValue::Heading(h) => Some(h.level),
            _ => None,
        };
        match level {
            None => {
                if let Some(found) = heading
                    && child.collect_text().trim().eq_ignore_ascii_case(wanted)
                {
                    level = Some(found);
                    out.push(child);
                }
            }
            Some(open) => {
                if heading.is_some_and(|found| found <= open) {
                    break;
                }
                out.push(child);
            }
        }
    }
    if level.is_some() { Some(out) } else { None }
}

/// A footnote's marker, `[1]`, drawn both where it is referenced and at the
/// head of its definition so the two read as the same thing.
fn footnote_marker(number: u32) -> String {
    format!("[{number}]")
}

/// One footnote definition, in the shape of a list item: the numbered marker
/// on the first row, any further blocks indented under it.
///
/// A rule before the first definition separates the notes from the document.
/// comrak has already moved every definition to the end and put them in
/// order of first reference, so one rule in front of the first is all it
/// takes, and `line` is that definition's own source line.
fn render_footnote(node: Node, ctx: &mut Ctx, name: &str, line: usize) {
    if !ctx.footnotes_started {
        ctx.footnotes_started = true;
        ctx.ensure_blank();
        ctx.push_row_fixed(
            vec![Span::new(Role::ThematicBreak, "\u{2500}".repeat(120))],
            line,
        );
    }
    ctx.ensure_blank();
    // The entry exists already: references render before the definitions,
    // and comrak drops a definition nothing refers to.
    let number = ctx.footnote_mut(name, 0).number;
    let row = ctx.rows.len();
    ctx.footnote_mut(name, number).definition_row = Some(row);
    let marker = Span::new(Role::FootnoteDef, format!("{} ", footnote_marker(number)));
    // A footnote's paragraphs are paragraphs: spaced, as a loose item's are.
    render_item(node, ctx, 0, marker, false);
}

fn render_item(item: Node, ctx: &mut Ctx, indent: usize, marker: Span, tight: bool) {
    let marker_width = marker.text.chars().count();
    // The marker row follows whatever came before it with no spacer of its
    // own: the list already put one there if the list is loose. So spacing
    // is off for the item's first block. In a tight list it stays off for
    // every block, which is what tight means. In a loose list the item's
    // later blocks are paragraphs in their own right and get the spacer a
    // paragraph gets - they used to run straight on from the first, because
    // spacing was off for the whole item whatever the list was.
    ctx.spacing_off += 1;
    let mut spacing_held = true;
    let mut first_row_done = false;
    for child in item.children() {
        if first_row_done && !tight && spacing_held {
            ctx.spacing_off -= 1;
            spacing_held = false;
        }
        let is_paragraph = {
            let data = child.data();
            matches!(data.value, NodeValue::Paragraph)
        };
        if is_paragraph {
            let (prefix, indent) = if first_row_done {
                // A second paragraph in the same item owes the marker's
                // width the same way any other later block does.
                (None, indent + marker_width)
            } else {
                (Some(marker.clone()), indent)
            };
            render_paragraph(child, ctx, indent, prefix);
        } else {
            render_one(child, ctx, indent + marker_width);
        }
        first_row_done = true;
    }
    if spacing_held {
        ctx.spacing_off -= 1;
    }
}

// ---------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------

/// A parsed table row: header flag, cell spans, and the source line it came
/// from.
struct RowData {
    header: bool,
    cells: Vec<Vec<Span>>,
    line: usize,
}

/// A rendered table: one aligned, fixed row per source line, with a divider
/// under the header. Column widths come from the widest cell in each column,
/// and alignment (center/right) pads within the column.
fn render_table(node: Node, ctx: &mut Ctx) {
    let (alignments, num_columns) = {
        let data = node.data();
        match &data.value {
            NodeValue::Table(t) => (t.alignments.clone(), t.num_columns),
            _ => return,
        }
    };
    if num_columns == 0 {
        return;
    }

    let rows: Vec<RowData> = node
        .children()
        .map(|row| {
            let (header, line) = {
                let data = row.data();
                #[allow(clippy::match_like_matches_macro)]
                let header = match data.value {
                    NodeValue::TableRow(is_header) => is_header,
                    _ => false,
                };
                (header, data.sourcepos.start.line)
            };
            let cells = row.children().map(cell_spans).collect();
            RowData {
                header,
                cells,
                line,
            }
        })
        .collect();

    let mut widths = vec![0usize; num_columns];
    for row in &rows {
        for (ci, cell) in row.cells.iter().enumerate() {
            if ci < num_columns {
                widths[ci] = widths[ci].max(spans_width(cell));
            }
        }
    }

    for row in &rows {
        emit_table_row(ctx, row, &widths, &alignments);
        if row.header {
            ctx.push_row_fixed(table_divider(&widths), row.line);
        }
    }
}

/// Render one table row as a fixed row: "| a | b |" with per-column padding
/// driven by alignment. Header cells are recolored to `TableHeader`.
fn emit_table_row(ctx: &mut Ctx, row: &RowData, widths: &[usize], alignments: &[TableAlignment]) {
    let mut out: Vec<Span> = Vec::new();
    push_span(&mut out, Role::Table, "| ");
    for ci in 0..widths.len() {
        let width = widths[ci];
        let cell = row.cells.get(ci).cloned().unwrap_or_default();
        let text_width = spans_width(&cell);
        let pad = width.saturating_sub(text_width);
        let (left, right) = match alignments.get(ci).unwrap_or(&TableAlignment::None) {
            TableAlignment::None | TableAlignment::Left => (0, pad),
            TableAlignment::Center => (pad / 2, pad - pad / 2),
            TableAlignment::Right => (pad, 0),
        };
        push_span(&mut out, Role::Table, &" ".repeat(left));
        for span in &cell {
            let span = if row.header {
                Span::new(Role::TableHeader, span.text.clone())
            } else {
                span.clone()
            };
            out.push(span);
        }
        push_span(&mut out, Role::Table, &" ".repeat(right));
        let last = ci + 1 == widths.len();
        if last {
            push_span(&mut out, Role::Table, " |");
        } else {
            push_span(&mut out, Role::Table, " | ");
        }
    }
    ctx.push_row_fixed(out, row.line);
}

/// The GFM-style divider row that sits under the table header.
fn table_divider(widths: &[usize]) -> Vec<Span> {
    let mut out = vec![Span::new(Role::Table, "|")];
    for width in widths {
        push_span(
            &mut out,
            Role::Table,
            &format!(" {} |", "-".repeat((*width).max(1))),
        );
    }
    out
}

/// Render a table cell's inline content into spans.
fn cell_spans(cell: Node) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut stack = Vec::new();
    for child in cell.children() {
        inline(child, &mut CellSink(&mut spans), &mut stack);
    }
    spans
}

/// The column width of a span run in terminal cells.
fn spans_width(spans: &[Span]) -> usize {
    spans
        .iter()
        .map(|span| UnicodeWidthStr::width(span.text.as_str()))
        .sum()
}

// ---------------------------------------------------------------------------
// Inline rendering
// ---------------------------------------------------------------------------

/// Any target of [`inline`] traversal: a row being built, or a cell buffer.
trait SpanSink {
    fn push_role(&mut self, role: Role, text: &str);
    fn break_row(&mut self);

    /// Record that a reference to `name` sits on the row being built. Only
    /// the paragraph builder can answer where that row will land, so a table
    /// cell takes the default and contributes nothing to the index: a
    /// footnote inside a cell still renders, it just cannot be jumped to.
    fn note_footnote(&mut self, _name: &str, _number: u32) {}

    /// Record an image placeholder on the row being built, for the same
    /// reason and with the same limit as `note_footnote`.
    fn note_image(&mut self, _alt: &str, _target: &str) {}
}

fn inline(node: Node, sink: &mut impl SpanSink, stack: &mut Vec<Role>) {
    let data = node.data();
    let value = &data.value;
    match value {
        NodeValue::Text(t) => {
            sink.push_role(combined_role(stack), t.as_ref());
            return;
        }
        NodeValue::Code(c) => {
            sink.push_role(Role::InlineCode, &c.literal);
            return;
        }
        NodeValue::FootnoteReference(r) => {
            sink.note_footnote(&r.name, r.ix);
            sink.push_role(Role::Footnote, &footnote_marker(r.ix));
            return;
        }
        NodeValue::Math(m) => {
            // `$$x$$` beside other text in a paragraph renders inline, and
            // its literal may hold newlines, which would corrupt the row a
            // span belongs to. Flattened to spaces, the way a soft break in
            // prose is.
            sink.push_role(Role::Math, &m.literal.replace('\n', " "));
            return;
        }
        NodeValue::Image(image) => {
            let alt = node.collect_text();
            let text = if alt.is_empty() {
                "[image]".to_string()
            } else {
                format!("[image: {alt}]")
            };
            sink.note_image(&alt, &image.url);
            sink.push_role(Role::ImagePlaceholder, &text);
            return;
        }
        NodeValue::Emph => stack.push(Role::Emphasis),
        NodeValue::Strong => stack.push(Role::Strong),
        NodeValue::Strikethrough => stack.push(Role::Strikethrough),
        NodeValue::Link(_) | NodeValue::WikiLink(_) => stack.push(Role::Link),
        NodeValue::SoftBreak | NodeValue::LineBreak => {
            sink.break_row();
            return;
        }
        _ => return,
    }
    for child in node.children() {
        inline(child, sink, stack);
    }
    stack.pop();
}

/// A single role for the current leaf text, given the stack of active inline
/// styles. Strong wins over emphasis, which wins over link, which wins over
/// strikethrough.
fn combined_role(stack: &[Role]) -> Role {
    for role in stack.iter().rev() {
        match role {
            Role::Strong => return Role::Strong,
            Role::Emphasis => return Role::Emphasis,
            Role::Link => return Role::Link,
            Role::Strikethrough => return Role::Strikethrough,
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
    /// The marker's width, once it has been emitted: what every later row of
    /// the same paragraph is indented by.
    hang: usize,
    spans: Vec<Span>,
}

impl SpanSink for LineBuilder<'_> {
    fn note_footnote(&mut self, name: &str, number: u32) {
        // `rows.len()` is the index the row under construction will take:
        // nothing pushes a row between here and the `emit_row` that pushes
        // this one, and a soft break emits at this same index.
        let row = self.ctx.rows.len();
        let note = self.ctx.footnote_mut(name, number);
        // Two references to one footnote on the same row are one place to
        // jump from, so the row is recorded once.
        if note.reference_rows.last() != Some(&row) {
            note.reference_rows.push(row);
        }
    }

    fn note_image(&mut self, alt: &str, target: &str) {
        let row = self.ctx.rows.len();
        self.ctx.images.push(ImageEntry {
            alt: alt.to_string(),
            target: target.to_string(),
            row,
        });
    }

    fn push_role(&mut self, role: Role, text: &str) {
        self.push(role, text);
    }

    fn break_row(&mut self) {
        if !self.spans.is_empty() {
            self.emit_row();
        }
    }
}

impl<'a> LineBuilder<'a> {
    fn new(ctx: &'a mut Ctx, line: usize, indent: usize, first_prefix: Option<Span>) -> Self {
        Self {
            ctx,
            line,
            indent,
            first_prefix,
            hang: 0,
            spans: Vec::new(),
        }
    }

    fn push(&mut self, role: Role, text: &str) {
        push_span(&mut self.spans, role, text);
    }

    fn emit_row(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        let mut pad = self.indent;
        match self.first_prefix.take() {
            // The marker opens the block, and its width is owed by every row
            // after it: a paragraph broken by a soft break hangs under the
            // item's text, not back at the margin.
            Some(marker) => {
                self.hang = UnicodeWidthStr::width(marker.text.as_str());
                spans.insert(0, marker);
            }
            None => pad += self.hang,
        }
        if pad > 0 && !spans.is_empty() {
            spans.insert(0, Span::new(Role::Plain, " ".repeat(pad)));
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

/// A [SpanSink] that appends into a plain span vector (used for table cells).
struct CellSink<'a>(&'a mut Vec<Span>);

impl SpanSink for CellSink<'_> {
    fn push_role(&mut self, role: Role, text: &str) {
        push_span(self.0, role, text);
    }

    fn break_row(&mut self) {
        // Table cells cannot hold line breaks; join with a space if parsed.
        push_span(self.0, Role::Plain, " ");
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
    /// How many lists the block being rendered is inside; the outermost one
    /// is set in from the margin.
    list_depth: u32,
    /// Set once a leading frontmatter block has been rendered.
    has_frontmatter: bool,
    /// Every image placeholder, in document order.
    images: Vec<ImageEntry>,
    /// Where an embed directive resolves from, if anywhere.
    embeds: Option<Embeds>,
    /// The chain of files being expanded, the document itself first. A
    /// target already in it would embed itself, directly or around a loop.
    embed_stack: Vec<PathBuf>,
    /// While set, every row claims this source line instead of its own. An
    /// embedded row comes from another file, and the only line in *this*
    /// file it can honestly point at is the directive that pulled it in.
    line_override: Option<usize>,
    /// The footnote index, in order of first reference, which is the order
    /// comrak hands the definitions over in.
    footnotes: Vec<FootnoteEntry>,
    /// Set once the first footnote definition has drawn its separating rule,
    /// so the rest do not each draw another.
    footnotes_started: bool,
    /// Set after a row the next block must sit directly under: a callout's
    /// title. The next `ensure_blank` consumes it and does nothing, so the
    /// title and the first line of the body read as one block.
    suppress_one_blank: bool,
}

impl Ctx {
    /// The index entry for one footnote, created on first sight.
    fn footnote_mut(&mut self, name: &str, number: u32) -> &mut FootnoteEntry {
        if let Some(position) = self.footnotes.iter().position(|note| note.name == name) {
            return &mut self.footnotes[position];
        }
        self.footnotes.push(FootnoteEntry {
            name: name.to_string(),
            number,
            reference_rows: Vec::new(),
            definition_row: None,
        });
        self.footnotes.last_mut().expect("just pushed")
    }

    /// A one-row explanation in place of an embed that could not be
    /// expanded. Visible on the page rather than silent: a directive that
    /// renders as nothing looks like a document with a hole in it.
    fn note_embed(&mut self, line: usize, message: String) {
        self.ensure_blank();
        self.push_row(
            vec![Span::new(Role::Diagnostic, format!("[{message}]"))],
            line,
        );
    }

    fn push_row(&mut self, spans: Vec<Span>, line: usize) {
        self.push_row_impl(spans, line, false);
    }

    fn push_row_fixed(&mut self, spans: Vec<Span>, line: usize) {
        self.push_row_impl(spans, line, true);
    }

    fn push_row_impl(&mut self, mut spans: Vec<Span>, line: usize, fixed: bool) {
        let line = self.line_override.unwrap_or(line);
        if !self.prelude.is_empty() {
            let mut all = self.prelude.clone();
            all.append(&mut spans);
            spans = all;
        }
        let blank = !fixed && self.spans_are_blank(&spans);
        self.rows.push(Row {
            spans,
            source_line: line,
            blank,
            fixed,
        });
    }

    /// A row is blank for spacing purposes when it has no content beyond the
    /// container markers we prepend - a blockquote's `> `, a callout's bar.
    fn spans_are_blank(&self, spans: &[Span]) -> bool {
        spans.iter().all(|span| span.role.is_block_marker())
    }

    fn is_last_blank(&self) -> bool {
        self.rows.last().is_some_and(|row| row.blank)
    }

    fn ensure_blank(&mut self) {
        // Exactly one call is swallowed, by whichever block comes next. Using
        // `spacing_off` here instead would also suppress the spacers *inside*
        // that block, which a loose list inside a callout still wants.
        if std::mem::take(&mut self.suppress_one_blank) {
            return;
        }
        if self.spacing_off == 0 && !self.rows.is_empty() && !self.is_last_blank() {
            let line = self.rows.last().map_or(1, |row| row.source_line);
            self.rows.push(Row {
                spans: self.prelude.clone(),
                source_line: line,
                blank: true,
                fixed: false,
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
/// The literal of a paragraph that holds nothing but one display-math span,
/// which is how comrak reports a `$$...$$` block: math is always an inline
/// node, so a block of it arrives wrapped in a paragraph of its own. A
/// paragraph with anything else in it renders as prose with a math span in
/// it, which is the right answer for `text $$x$$ text`.
fn display_math(node: Node) -> Option<String> {
    let mut children = node.children();
    let only = children.next()?;
    if children.next().is_some() {
        return None;
    }
    match &only.data().value {
        NodeValue::Math(m) if m.display_math => Some(m.literal.clone()),
        _ => None,
    }
}

/// The rows of a display-math block, and how far below the paragraph's own
/// source line the first of them sits. `$$\nx^2\n$$` keeps the newlines in
/// its literal, so the content starts one line down; `$$x^2$$` on one line
/// starts on that line. Same shape as a fenced code block's `line + fenced`.
fn math_lines(literal: &str) -> (Vec<String>, usize) {
    let (body, offset) = match literal.strip_prefix('\n') {
        Some(rest) => (rest, 1),
        None => (literal, 0),
    };
    let body = body.strip_suffix('\n').unwrap_or(body);
    (
        body.split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
            .collect(),
        offset,
    )
}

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

/// The YAML lines of a frontmatter block: the literal's delimiter lines and a
/// trailing blank are dropped, so only the content renders.
fn frontmatter_lines(literal: &str) -> Vec<String> {
    let mut out = split_code_literal(literal);
    while out.last().is_some_and(|line| line.is_empty()) {
        out.pop();
    }
    if out.first().is_some_and(|line| line.trim() == "---") {
        out.remove(0);
    }
    if out.last().is_some_and(|line| line.trim() == "---") {
        out.pop();
    }
    while out.last().is_some_and(|line| line.is_empty()) {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::render;
    use crate::core::model::{CalloutKind, Role};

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
        assert_eq!(rows, vec!["# H", "", "paragraph"]);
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
        // A fence naming a language emi does not highlight, so every span
        // in the block is the one role an unhighlighted block carries. The
        // highlighted case is `syntax.rs`'s business.
        let doc = render("```go\nfunc main() {}\n```\n\n    indented\n");
        let expected: Vec<(String, Role)> = vec![
            ("func main() {}".into(), Role::CodeBlock),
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
    fn code_rows_are_marked_fixed() {
        let doc = render("```\nlet x = 1;\n```\n");
        assert!(doc.rows.iter().any(|row| row.fixed && row.source_line == 2));
    }

    #[test]
    fn ordered_list_numbers_and_nested_bullets() {
        let doc = render("1. first\n2. second\n   - nested\n");
        let rows = plain_rows(&doc);
        assert_eq!(rows, vec!["  1. first", "  2. second", "     • nested"]);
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
        // A leading `---` is frontmatter in emi's dialect; use `***` for a
        // rule that starts a document.
        let doc = render("***\n");
        assert!(
            doc.rows[0]
                .spans
                .iter()
                .any(|s| s.role == Role::ThematicBreak)
        );
    }

    #[test]
    fn mid_file_rule_stays_a_rule() {
        let doc = render("text\n\n---\n");
        assert!(
            doc.rows.iter().any(
                |r| r.source_line == 3 && r.spans.iter().any(|s| s.role == Role::ThematicBreak)
            )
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
        assert!(doc.source_lines.is_empty());
    }

    #[test]
    fn strikethrough_text_gets_its_role() {
        let doc = render("~~done~~ and *~~both~~*\n");
        let row = &doc.rows[0];
        assert!(
            row.spans
                .iter()
                .any(|s| s.role == Role::Strikethrough && s.text == "done")
        );
    }

    #[test]
    fn task_list_items_render_checkboxes() {
        let doc = render("- [x] shipped\n- [ ] pending\n");
        let rows = plain_rows(&doc);
        assert_eq!(rows, vec!["  ☑ shipped", "  ☐ pending"]);
        let first = &doc.rows[0];
        assert!(first.spans.iter().any(|s| s.role == Role::TaskList));
    }

    #[test]
    fn table_renders_aligned_rows_with_divider() {
        let doc =
            render("| name | score |\n|:-----|------:|\n| ada  |    10 |\n| bob  |    42 |\n");
        let rows = plain_rows(&doc);
        assert_eq!(
            rows,
            vec![
                "| name | score |",
                "| ---- | ----- |",
                "| ada  |    10 |",
                "| bob  |    42 |",
            ]
        );
        // Widths: name len 4, score len 5. Header "score" padded left (right
        // aligned), body "10"/"42" padded left to width 5.
        assert!(doc.rows.iter().any(|r| r.fixed));
        let header = &doc.rows[0];
        assert!(
            header
                .spans
                .iter()
                .any(|s| s.role == Role::TableHeader && s.text == "score")
        );
    }

    #[test]
    fn frontmatter_parses_and_flags_doc() {
        let doc = render("---\ntitle: My Doc\ntags: [a, b]\n---\n\n# Body\n");
        assert!(doc.has_frontmatter);
        let fm_rows: Vec<&crate::core::model::Row> = doc
            .rows
            .iter()
            .filter(|r| r.spans.iter().any(|s| s.role == Role::Frontmatter))
            .collect();
        let text: Vec<String> = fm_rows
            .iter()
            .map(|r| r.spans.iter().map(|s| s.text.as_str()).collect::<String>())
            .collect();
        assert_eq!(text, vec!["title: My Doc", "tags: [a, b]"]);
        assert!(fm_rows.iter().all(|r| r.fixed));
        // Frontmatter occupies source lines 2 and 3.
        assert_eq!(fm_rows[0].source_line, 2);
        assert_eq!(fm_rows[1].source_line, 3);
    }

    #[test]
    fn source_lines_store_the_bytes() {
        let doc = render("alpha\nbeta\n");
        assert_eq!(doc.source_lines, vec!["alpha", "beta"]);
        assert_eq!(doc.total_source_lines, 2);
    }

    #[test]
    fn collects_links_autolinks_and_wikilinks_in_order() {
        let doc = render(
            "See [docs](docs/a.md) and <https://example.com>.\n\nThen [[Note Name|the note]].\n",
        );
        let links: Vec<(String, String, usize)> = doc
            .links
            .iter()
            .map(|l| (l.text.clone(), l.target.clone(), l.source_line))
            .collect();
        assert_eq!(
            links,
            vec![
                ("docs".to_string(), "docs/a.md".to_string(), 1),
                (
                    "https://example.com".to_string(),
                    "https://example.com".to_string(),
                    1
                ),
                ("the note".to_string(), "Note Name".to_string(), 3),
            ]
        );
    }

    #[test]
    fn wikilink_without_alias_uses_the_target_as_text() {
        let doc = render("[[Just A Note]]\n");
        assert_eq!(doc.links.len(), 1);
        assert_eq!(doc.links[0].text, "Just A Note");
        assert_eq!(doc.links[0].target, "Just A Note");
    }

    // -- callouts (milestone 6 task 1) ---------------------------------------

    /// Every role on a row, in order, for asserting the shape of a block.
    fn roles(doc: &crate::core::model::RenderedDoc, row: usize) -> Vec<Role> {
        doc.rows[row].spans.iter().map(|span| span.role).collect()
    }

    #[test]
    fn a_callout_renders_a_titled_block_with_a_bar() {
        let doc = render("> [!NOTE]\n> Something of note.\n");
        assert_eq!(plain_rows(&doc), vec!["▌ Note", "▌ Something of note."]);
        assert_eq!(
            roles(&doc, 0),
            vec![
                Role::Callout(CalloutKind::Note),
                Role::CalloutTitle(CalloutKind::Note)
            ]
        );
        // The body keeps the bar and is otherwise ordinary prose; tinting it
        // as well would make a callout unreadable rather than noticeable.
        assert_eq!(
            roles(&doc, 1),
            vec![Role::Callout(CalloutKind::Note), Role::Plain]
        );
    }

    #[test]
    fn every_alert_type_maps_to_its_kind() {
        for (written, kind, title) in [
            ("NOTE", CalloutKind::Note, "Note"),
            ("TIP", CalloutKind::Tip, "Tip"),
            ("IMPORTANT", CalloutKind::Important, "Important"),
            ("WARNING", CalloutKind::Warning, "Warning"),
            ("CAUTION", CalloutKind::Caution, "Caution"),
        ] {
            let doc = render(&format!("> [!{written}]\n> body\n"));
            assert_eq!(
                roles(&doc, 0),
                vec![Role::Callout(kind), Role::CalloutTitle(kind)],
                "{written}"
            );
            assert_eq!(doc.rows[0].spans[1].text, title, "{written}");
        }
    }

    #[test]
    fn the_type_is_case_insensitive() {
        let doc = render("> [!note]\n> lower.\n");
        assert_eq!(roles(&doc, 0)[1], Role::CalloutTitle(CalloutKind::Note));
    }

    #[test]
    fn a_callout_can_override_its_title() {
        let doc = render("> [!warning] Read this first\n> body\n");
        assert_eq!(doc.rows[0].spans[1].text, "Read this first");
        // Still a warning, whatever it is called.
        assert_eq!(
            doc.rows[0].spans[1].role,
            Role::CalloutTitle(CalloutKind::Warning)
        );
    }

    #[test]
    fn an_unknown_type_stays_an_ordinary_blockquote() {
        // `[!NOPE]` is not an alert, so the text is the author's and is shown
        // as written rather than swallowed as a marker for nothing.
        let doc = render("> [!NOPE]\n> body\n");
        assert_eq!(plain_rows(&doc), vec!["> [!NOPE]", "> body"]);
        assert_eq!(roles(&doc, 0), vec![Role::BlockQuote, Role::Plain]);
    }

    #[test]
    fn the_title_and_the_body_are_not_separated_by_a_spacer() {
        // They are one block to a reader. The row after the title is the body.
        let doc = render("> [!TIP]\n> advice\n");
        assert!(!doc.rows[1].blank, "{:?}", plain_rows(&doc));
    }

    #[test]
    fn a_callout_with_no_body_still_announces_itself() {
        let doc = render("> [!TIP]\n\nAfter.\n");
        // And it does not swallow the spacer before whatever follows: the
        // suppressed blank belongs to the body that never came.
        assert_eq!(plain_rows(&doc), vec!["▌ Tip", "", "After."]);
    }

    #[test]
    fn a_loose_list_inside_a_callout_keeps_its_own_spacing() {
        // The title suppresses exactly one spacer, not every spacer inside
        // the block.
        let doc = render("> [!IMPORTANT]\n> - one\n>\n> - two\n");
        assert_eq!(
            plain_rows(&doc),
            vec!["▌ Important", "▌   • one", "▌ ", "▌   • two"]
        );
    }

    /// A directory of markdown files, and the embed context for one of them.
    fn embed_tree(files: &[(&str, &str)]) -> (tempfile::TempDir, super::Embeds) {
        let dir = tempfile::tempdir().expect("temp dir");
        for (name, body) in files {
            std::fs::write(dir.path().join(name), body).expect("write");
        }
        let embeds = super::Embeds {
            current: dir.path().join(files[0].0),
            root: dir.path().to_path_buf(),
        };
        (dir, embeds)
    }

    /// Not a test: a measurement, for the question of whether embedded
    /// files should be cached across renders. Run it with
    /// `cargo test --release --lib embed_render_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn embed_render_timing() {
        let note: String = (0..2000)
            .map(|i| format!("Line {i} of the note, with a few words in it.\n"))
            .collect();
        let names: Vec<String> = (0..20).map(|i| format!("n{i}.md")).collect();
        let host: String = names
            .iter()
            .map(|name| format!("![[{}]]\n\n", name.trim_end_matches(".md")))
            .collect();
        let mut files: Vec<(&str, &str)> = vec![("host.md", host.as_str())];
        for name in &names {
            files.push((name.as_str(), note.as_str()));
        }
        let (dir, embeds) = embed_tree(&files);
        let probe = super::render_in(&host, Some(embeds.clone()));
        let notes: Vec<String> = probe
            .rows
            .iter()
            .flat_map(|row| row.spans.iter())
            .filter(|span| span.text.starts_with("embed "))
            .map(|span| span.text.clone())
            .take(3)
            .collect();
        println!(
            "rows rendered: {}; embed notes: {notes:?}",
            probe.rows.len()
        );
        let runs = 20;
        let start = std::time::Instant::now();
        for _ in 0..runs {
            let doc = super::render_in(&host, Some(embeds.clone()));
            assert!(doc.rows.len() > 20);
        }
        let with_embeds = start.elapsed() / runs;
        let flat: String = note.repeat(20);
        let start = std::time::Instant::now();
        for _ in 0..runs {
            let doc = super::render(&flat);
            assert!(doc.rows.len() > 20);
        }
        let flat_time = start.elapsed() / runs;
        let start = std::time::Instant::now();
        for _ in 0..runs {
            for name in &names {
                std::fs::read_to_string(dir.path().join(name)).unwrap();
            }
        }
        let reads = start.elapsed() / runs;
        println!(
            "render with 20 embeds of 2000 lines: {with_embeds:?}; the same text flat: {flat_time:?}; reading the 20 files: {reads:?}"
        );
        drop(dir);
    }

    fn render_embedded(files: &[(&str, &str)]) -> crate::core::model::RenderedDoc {
        let (dir, embeds) = embed_tree(files);
        let doc = super::render_in(files[0].1, Some(embeds));
        drop(dir);
        doc
    }

    #[test]
    fn a_loose_item_spaces_its_paragraphs_and_a_tight_one_does_not() {
        // The list loop spaced the items of a loose list; the paragraphs
        // inside one item ran together regardless, because spacing was off
        // for the whole item whatever the list was.
        let loose = super::render("- first\n\n  second paragraph\n\n- next item\n");
        let texts: Vec<String> = loose
            .rows
            .iter()
            .map(|row| {
                row.spans
                    .iter()
                    .map(|s| s.text.as_str())
                    .collect::<String>()
            })
            .collect();
        let first = texts.iter().position(|t| t.contains("first")).unwrap();
        let second = texts
            .iter()
            .position(|t| t.contains("second paragraph"))
            .unwrap();
        assert_eq!(second, first + 2, "one spacer between them: {texts:?}");
        assert!(loose.rows[first + 1].blank);

        // A tight item holding a nested list stays tight.
        let tight = super::render("- first\n  - nested\n- next\n");
        assert!(
            !tight
                .rows
                .iter()
                .any(|row| row.blank && row.source_line < 3),
            "no spacer inside a tight list"
        );
    }

    #[test]
    fn an_embed_transcludes_the_other_file_behind_a_gutter() {
        let doc = render_embedded(&[
            ("host.md", "Before.\n\n![[note]]\n\nAfter.\n"),
            ("note.md", "# Note\n\nThe note's body.\n"),
        ]);
        assert_eq!(
            plain_rows(&doc),
            vec![
                "Before.",
                "",
                "\u{250a} # Note",
                "\u{250a} ",
                "\u{250a} The note's body.",
                "",
                "After.",
            ]
        );
    }

    #[test]
    fn an_embedded_row_points_at_the_directive_that_pulled_it_in() {
        // Those rows are not in this file. The directive's line is the only
        // line in it they can honestly claim, and search, the cursor and the
        // task toggle all go through `source_line`.
        let doc = render_embedded(&[
            ("host.md", "One.\n\nTwo.\n\n![[note]]\n"),
            ("note.md", "# Note\n\nBody.\n"),
        ]);
        for row in &doc.rows {
            if row.spans.iter().any(|s| s.role == Role::Embed) {
                assert_eq!(row.source_line, 5, "{row:?}");
            }
        }
    }

    #[test]
    fn an_embed_can_name_one_heading() {
        let doc = render_embedded(&[
            ("host.md", "![[note#Second]]\n"),
            (
                "note.md",
                "# First\n\nNot this.\n\n# Second\n\nThis one.\n\n## Under second\n\nAnd this.\n\n# Third\n\nNor this.\n",
            ),
        ]);
        assert_eq!(
            plain_rows(&doc),
            vec![
                "\u{250a} # Second",
                "\u{250a} ",
                "\u{250a} This one.",
                "\u{250a} ",
                "\u{250a} ## Under second",
                "\u{250a} ",
                "\u{250a} And this.",
            ]
        );
    }

    #[test]
    fn a_named_heading_match_ignores_case() {
        let doc = render_embedded(&[
            ("host.md", "![[note#second]]\n"),
            ("note.md", "# First\n\n# Second\n\nBody.\n"),
        ]);
        assert_eq!(
            plain_rows(&doc),
            vec!["\u{250a} # Second", "\u{250a} ", "\u{250a} Body."]
        );
    }

    #[test]
    fn an_embed_nests_and_stops_at_the_depth_cap() {
        // Four files deep is allowed; the fifth says so on the page.
        let doc = render_embedded(&[
            ("a.md", "![[b]]\n"),
            ("b.md", "![[c]]\n"),
            ("c.md", "![[d]]\n"),
            ("d.md", "![[e]]\n"),
            ("e.md", "![[f]]\n"),
            ("f.md", "Too deep to reach.\n"),
        ]);
        let rows = plain_rows(&doc);
        assert!(
            rows.iter().all(|row| !row.contains("Too deep to reach")),
            "{rows:?}"
        );
        assert!(
            rows.iter().any(|row| row.contains("embed too deep")),
            "{rows:?}"
        );
    }

    #[test]
    fn an_embed_cycle_is_reported_rather_than_followed() {
        let doc = render_embedded(&[("a.md", "A.\n\n![[b]]\n"), ("b.md", "B.\n\n![[a]]\n")]);
        let rows = plain_rows(&doc);
        assert!(
            rows.iter()
                .any(|row| row.contains("embed would repeat itself")),
            "{rows:?}"
        );
    }

    #[test]
    fn a_file_cannot_embed_itself() {
        let doc = render_embedded(&[("a.md", "A.\n\n![[a]]\n")]);
        let rows = plain_rows(&doc);
        assert!(
            rows.iter()
                .any(|row| row.contains("embed would repeat itself")),
            "{rows:?}"
        );
    }

    #[test]
    fn a_missing_embed_says_so_on_the_page() {
        // Rendering nothing would look like a document with a hole in it.
        let doc = render_embedded(&[("host.md", "![[nowhere]]\n")]);
        assert_eq!(plain_rows(&doc), vec!["[embed not found: nowhere]"]);
    }

    #[test]
    fn a_missing_heading_says_so_on_the_page() {
        let doc = render_embedded(&[
            ("host.md", "![[note#Absent]]\n"),
            ("note.md", "# Present\n\nBody.\n"),
        ]);
        assert_eq!(
            plain_rows(&doc),
            vec!["[embed has no heading: note#Absent]"]
        );
    }

    #[test]
    fn an_embed_directive_inside_a_sentence_is_text() {
        // A document transcluded into the middle of a sentence is not a thing
        // a document can mean, so only a paragraph of its own is a directive.
        let doc = render_embedded(&[
            ("host.md", "See ![[note]] for more.\n"),
            ("note.md", "Body.\n"),
        ]);
        assert_eq!(plain_rows(&doc), vec!["See ![[note]] for more."]);
    }

    #[test]
    fn an_embed_with_no_file_context_stays_as_written() {
        // The editor's source view and a bare-string render have nowhere to
        // resolve from, and the directive is the text the author typed.
        let doc = render("Before.\n\n![[note]]\n");
        assert_eq!(plain_rows(&doc), vec!["Before.", "", "![[note]]"]);
    }

    #[test]
    fn an_embedded_heading_joins_the_outline() {
        let doc = render_embedded(&[
            ("host.md", "# Host\n\n![[note]]\n"),
            ("note.md", "# Note\n\nBody.\n"),
        ]);
        let titles: Vec<&str> = doc.headings.iter().map(|h| h.text.as_str()).collect();
        assert_eq!(titles, vec!["Host", "Note"]);
        // And its row index points at the row it was actually drawn on.
        let entry = &doc.headings[1];
        assert_eq!(plain_rows(&doc)[entry.row_index], "\u{250a} # Note");
    }

    #[test]
    fn a_wrapped_embedded_row_keeps_the_gutter() {
        let doc = render_embedded(&[
            ("host.md", "![[note]]\n"),
            ("note.md", "One two three four five six seven eight.\n"),
        ]);
        let wrapped = crate::core::layout::Layout::build(&doc, 16, true, false, 4);
        for row in &wrapped.rows {
            let text = crate::core::layout::Layout::row_text(row);
            assert!(text.starts_with('\u{250a}'), "{text:?}");
        }
    }

    #[test]
    fn an_image_is_indexed_with_its_alt_and_target() {
        let doc = render("Before.\n\nSee ![a diagram](diagram.png) here.\n");
        assert_eq!(doc.images.len(), 1);
        let image = &doc.images[0];
        assert_eq!(image.alt, "a diagram");
        assert_eq!(image.target, "diagram.png");
        // The row the placeholder landed on, not the source line.
        assert_eq!(plain_rows(&doc)[image.row], "See [image: a diagram] here.");
    }

    #[test]
    fn an_image_with_no_alt_still_indexes_its_target() {
        let doc = render("![](bare.png)\n");
        assert_eq!(plain_rows(&doc), vec!["[image]"]);
        assert_eq!(doc.images[0].alt, "");
        assert_eq!(doc.images[0].target, "bare.png");
    }

    #[test]
    fn images_are_indexed_in_document_order() {
        let doc = render("![one](1.png)\n\n![two](2.png) and ![three](3.png)\n");
        let targets: Vec<&str> = doc.images.iter().map(|i| i.target.as_str()).collect();
        assert_eq!(targets, vec!["1.png", "2.png", "3.png"]);
        // Two on one row share it.
        assert_eq!(doc.images[1].row, doc.images[2].row);
    }

    #[test]
    fn a_soft_break_inside_a_list_item_hangs_under_the_text() {
        // The source broke the line itself, so this is not a wrap and the
        // layout never sees it. The row still owes the marker's width.
        let doc = render("- first line\n  second line\n");
        assert_eq!(
            plain_rows(&doc),
            vec!["  \u{2022} first line", "    second line"]
        );
    }

    #[test]
    fn a_later_paragraph_in_a_list_item_hangs_too() {
        // A blank line between the blocks makes the list loose, so the two
        // paragraphs get a spacer as well as the hanging indent this is
        // about.
        let doc = render("- first paragraph\n\n  second paragraph\n");
        assert_eq!(
            plain_rows(&doc),
            vec!["  \u{2022} first paragraph", "", "    second paragraph"]
        );
    }

    #[test]
    fn a_footnote_definition_hangs_under_its_number() {
        let doc = render("A[^a] claim.\n\n[^a]: first line\n    second line\n");
        let rows = plain_rows(&doc);
        let note = rows.iter().position(|row| row.starts_with("[1]")).unwrap();
        assert_eq!(rows[note], "[1] first line");
        assert_eq!(rows[note + 1], "    second line");
    }

    #[test]
    fn a_footnote_reference_renders_as_its_number() {
        let doc = render("A claim[^src].\n\n[^src]: The source.\n");
        assert_eq!(plain_rows(&doc)[0], "A claim[1].");
        assert!(
            doc.rows[0]
                .spans
                .iter()
                .any(|s| s.role == Role::Footnote && s.text == "[1]")
        );
    }

    #[test]
    fn definitions_move_to_the_end_in_reference_order() {
        // Written z then a, referenced a then z: the page shows a first.
        let doc = render("One[^a] two[^z].\n\n[^z]: Zed.\n\n[^a]: Ay.\n\nTrailing.\n");
        let rows = plain_rows(&doc);
        let notes: Vec<&String> = rows.iter().filter(|row| row.starts_with('[')).collect();
        assert_eq!(notes, vec!["[1] Ay.", "[2] Zed."]);
        // And after the body, not where they were written.
        let trailing = rows.iter().position(|row| row == "Trailing.").unwrap();
        let first_note = rows.iter().position(|row| row == "[1] Ay.").unwrap();
        assert!(trailing < first_note);
    }

    #[test]
    fn a_rule_separates_the_notes_from_the_document() {
        let doc = render("One[^a] two[^z].\n\n[^a]: Ay.\n\n[^z]: Zed.\n");
        let rules = doc
            .rows
            .iter()
            .filter(|row| row.spans.iter().any(|s| s.role == Role::ThematicBreak))
            .count();
        // One rule for the whole section, not one per note.
        assert_eq!(rules, 1);
    }

    #[test]
    fn the_index_records_both_ends_of_a_footnote() {
        let doc = render("A[^src] claim.\n\n[^src]: The source.\n");
        assert_eq!(doc.footnotes.len(), 1);
        let note = &doc.footnotes[0];
        assert_eq!(note.name, "src");
        assert_eq!(note.number, 1);
        assert_eq!(note.reference_rows, vec![0]);
        assert!(note.definition_row.is_some());
    }

    #[test]
    fn two_references_on_one_row_are_one_place_to_jump_from() {
        let doc = render("Here[^a] and here[^a].\n\n[^a]: Ay.\n");
        assert_eq!(doc.footnotes[0].reference_rows, vec![0]);
    }

    #[test]
    fn a_definition_nothing_refers_to_disappears() {
        // comrak drops it, so the text the author wrote is not on the page.
        // Locked rather than endorsed: emi cannot show what it is not given,
        // and reporting it belongs in diagnostics.
        let doc = render("Body.\n\n[^spare]: Never referenced.\n");
        assert_eq!(plain_rows(&doc), vec!["Body."]);
        assert!(doc.footnotes.is_empty());
    }

    #[test]
    fn a_reference_with_no_definition_stays_literal() {
        let doc = render("A claim[^missing].\n");
        assert_eq!(plain_rows(&doc), vec!["A claim[^missing]."]);
        assert!(doc.footnotes.is_empty());
    }

    #[test]
    fn a_footnote_jump_goes_to_the_definition_and_back() {
        let doc = render("A[^a] claim.\n\nBody.\n\n[^a]: Ay.\n");
        let definition = doc.footnotes[0].definition_row.unwrap();
        // From the top of the document, to the definition.
        assert_eq!(doc.footnote_jump(0), Some(definition));
        // And from the definition, back to the reference.
        assert_eq!(doc.footnote_jump(definition), Some(0));
    }

    #[test]
    fn a_footnote_jump_from_below_every_footnote_goes_nowhere() {
        let doc = render("A[^a] claim.\n\n[^a]: Ay.\n");
        assert_eq!(doc.footnote_jump(doc.rows.len()), None);
    }

    #[test]
    fn a_document_without_footnotes_has_nowhere_to_jump() {
        let doc = render("Just prose.\n");
        assert_eq!(doc.footnote_jump(0), None);
    }

    #[test]
    fn inline_math_gets_its_own_role_without_the_delimiters() {
        let doc = render("The identity $e^{i\\pi} = -1$ closes it.\n");
        assert_eq!(
            plain_rows(&doc),
            vec!["The identity e^{i\\pi} = -1 closes it."]
        );
        assert!(
            doc.rows[0]
                .spans
                .iter()
                .any(|s| s.role == Role::Math && s.text == "e^{i\\pi} = -1")
        );
    }

    #[test]
    fn a_display_math_block_is_its_own_fixed_rows() {
        let doc = render("Before.\n\n$$\nx^2 + y^2 = z^2\n$$\n\nAfter.\n");
        assert_eq!(
            plain_rows(&doc),
            vec!["Before.", "", "x^2 + y^2 = z^2", "", "After."]
        );
        // Fixed, so a formula pans instead of wrapping at a word boundary
        // and becoming a different formula.
        let math = &doc.rows[2];
        assert!(math.fixed);
        assert_eq!(math.spans[0].role, Role::Math);
    }

    #[test]
    fn a_display_math_block_keeps_its_own_line_numbers() {
        // The literal holds the newlines, so the content starts one line
        // below the paragraph that wraps it.
        let doc = render("Before.\n\n$$\nfirst\nsecond\n$$\n");
        assert_eq!(doc.rows[2].source_line, 4);
        assert_eq!(doc.rows[3].source_line, 5);
    }

    #[test]
    fn a_one_line_display_block_starts_on_its_own_line() {
        let doc = render("$$x = y$$\n");
        assert_eq!(plain_rows(&doc), vec!["x = y"]);
        assert_eq!(doc.rows[0].source_line, 1);
        assert!(doc.rows[0].fixed);
    }

    #[test]
    fn display_math_beside_prose_stays_inline() {
        // A paragraph with anything else in it is prose, whatever the
        // delimiter count says, and the row must not break.
        let doc = render("Leading $$a$$ then words.\n");
        assert_eq!(plain_rows(&doc), vec!["Leading a then words."]);
        assert!(!doc.rows[0].fixed);
    }

    #[test]
    fn an_inline_display_span_does_not_break_its_row() {
        // `$$`-delimited math may legally span lines. Inline, those newlines
        // would split one row's spans across two rows' worth of text.
        let doc = render("Before $$\na\nb\n$$ after.\n");
        assert_eq!(plain_rows(&doc).len(), 1);
        assert!(!plain_rows(&doc)[0].contains('\n'));
    }

    #[test]
    fn display_math_inside_a_blockquote_keeps_the_marker() {
        let doc = render("> Quoted $x$ and\n>\n> $$\n> a + b\n> $$\n");
        assert_eq!(plain_rows(&doc), vec!["> Quoted x and", "> ", "> a + b"]);
    }

    #[test]
    fn prose_about_money_is_not_math() {
        // pandoc's heuristic: a space may not follow the opener or sit
        // inside the span, and a digit may not follow the closer.
        for text in [
            "It costs $5 to $10 a month.\n",
            "It costs $5-$10 a month.\n",
            "A price of \\$5 stays text.\n",
        ] {
            let doc = render(text);
            assert!(
                doc.rows[0].spans.iter().all(|s| s.role != Role::Math),
                "{text:?} should not parse as math"
            );
        }
    }

    #[test]
    fn a_bare_shell_variable_is_the_heuristic_s_blind_spot() {
        // Locked, not endorsed: "$HOME/$USER" reads as math because no rule
        // rejects it. Backticks are the fix, and this test exists so the
        // behavior cannot change without someone deciding to change it.
        let doc = render("Use $HOME/$USER paths.\n");
        assert!(
            doc.rows[0]
                .spans
                .iter()
                .any(|s| s.role == Role::Math && s.text == "HOME/")
        );
    }

    #[test]
    fn an_unclosed_display_fence_stays_text() {
        // A blank line ends the paragraph, so neither `$$` finds a partner.
        let doc = render("$$\n\n$$\n");
        assert!(
            doc.rows
                .iter()
                .flat_map(|row| &row.spans)
                .all(|s| s.role != Role::Math)
        );
    }

    #[test]
    fn a_callout_inside_a_blockquote_carries_both_markers() {
        let doc = render("> outer\n>\n> > [!CAUTION]\n> > careful\n");
        assert_eq!(
            roles(&doc, 2),
            vec![
                Role::BlockQuote,
                Role::Callout(CalloutKind::Caution),
                Role::CalloutTitle(CalloutKind::Caution)
            ]
        );
    }

    #[test]
    fn a_callouts_spacer_rows_count_as_blank() {
        // A row holding only the bar is a spacer. Were it counted as content,
        // `ensure_blank` would stack spacers inside every callout.
        let doc = render("> [!NOTE]\n> one\n>\n> two\n");
        let spacer = &doc.rows[2];
        assert!(spacer.blank, "{:?}", plain_rows(&doc));
        assert_eq!(spacer.spans.len(), 1);
        assert!(spacer.spans[0].role.is_block_marker());
    }

    #[test]
    fn a_callout_body_keeps_its_own_source_lines() {
        // Search, diagnostics and the cursor all map through these.
        let doc = render("intro\n\n> [!NOTE]\n> noted\n");
        assert_eq!(doc.rows[2].source_line, 3, "the title row");
        assert_eq!(doc.rows[3].source_line, 4, "the body row");
    }
}

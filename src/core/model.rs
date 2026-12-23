/// Which kind of callout a `> [!type]` block is.
///
/// The five GitHub alert types, which is what comrak parses and what every
/// editor that writes them emits. A sixth would need comrak to know it first,
/// so this list is not emi's to extend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    /// The title shown when the callout does not override it.
    pub fn title(self) -> &'static str {
        match self {
            CalloutKind::Note => "Note",
            CalloutKind::Tip => "Tip",
            CalloutKind::Important => "Important",
            CalloutKind::Warning => "Warning",
            CalloutKind::Caution => "Caution",
        }
    }

    /// Every kind, for the theme tables and the tests over them.
    pub fn all() -> [CalloutKind; 5] {
        [
            CalloutKind::Note,
            CalloutKind::Tip,
            CalloutKind::Important,
            CalloutKind::Warning,
            CalloutKind::Caution,
        ]
    }
}

/// A semantic role for a run of rendered text. Core never names a color; the
/// UI resolves each role to a concrete style through a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Plain,
    Heading(u8),
    Emphasis,
    Strong,
    InlineCode,
    CodeBlock,
    BlockQuote,
    /// The tinted bar down the left of a callout block.
    Callout(CalloutKind),
    /// A callout's title row.
    CalloutTitle(CalloutKind),
    /// The gutter down the left of content transcluded from another file by
    /// an `![[embed]]` directive.
    Embed,
    /// A footnote's `[1]` where it is referenced, inside the prose.
    Footnote,
    /// A footnote's `[1]` at the head of its definition. The same text as a
    /// reference, and the themes draw it the same, but it is a block's
    /// opening marker rather than a word in a sentence, and the layout has
    /// to tell those apart to hang the note's later rows under its text.
    FootnoteDef,
    /// A math span, inline `$x$` or a display `$$...$$` block. One role for
    /// both: a terminal cannot typeset either, so nothing a reader needs is
    /// carried by telling them apart in color, and display math is already
    /// set off by sitting alone on its own rows.
    Math,
    // The code token roles. Everything a highlighted block holds that is
    // not one of these - identifiers, operators, punctuation, whitespace -
    // keeps `CodeBlock`, which is also what an unhighlighted block is
    // painted with from end to end.
    /// A keyword in a highlighted code block.
    CodeKeyword,
    /// A string or character literal in a highlighted code block.
    CodeString,
    /// A comment in a highlighted code block.
    CodeComment,
    /// A numeric literal in a highlighted code block.
    CodeNumber,
    /// A line, or the head of one, that talks to the toolchain rather than
    /// the program: a C preprocessor directive, an AutoIt `#include` or
    /// `@macro`, a Python decorator, a fence inside a highlighted markdown
    /// block.
    CodeMeta,
    ListBullet,
    ListNumber,
    Link,
    ImagePlaceholder,
    ThematicBreak,
    StatusLine,
    Strikethrough,
    TaskList,
    Frontmatter,
    Table,
    TableHeader,
    /// Live search-hit highlighting.
    Match,
    /// The in-file search input bar.
    Prompt,
    OutlineItem,
    /// The outline's selected heading while the keys are the outline's.
    OutlineActive,
    /// The heading being read, while the keys are the document's.
    OutlineCurrent,
    Diagnostic,
    /// The column drawn between two side-by-side windows.
    Border,
    /// The frame of an overlay or a menu, and the mark at the start of the
    /// title strip of the window that has the keys.
    BorderFocus,
    /// The title strip of a window that has not got the keys; the one that
    /// has them is `StatusLine`.
    PaneTitle,
    /// The bar along the bottom of the screen.
    StatusBar,
    /// The bar's first word while the focused window is the reader.
    ModeRead,
    /// And while it is the editor.
    ModeEdit,
    /// The bar's first word while a panel has the keys.
    ModePanel,
    /// A tab in the top tab bar.
    Tab,
    /// The active tab in the top tab bar.
    TabActive,
    /// A row in the fuzzy file picker.
    Picker,
    /// The selected row in the fuzzy file picker.
    PickerActive,
    /// A directory row in the file browser.
    BrowserDir,
    /// A markdown-file row in the file browser.
    BrowserFile,
    /// A file in the panel that is not markdown.
    BrowserOther,
    /// The selected row in the file browser.
    BrowserActive,
    /// The file browser's breadcrumb/title row.
    BrowserTitle,
    /// A row in the document's link list.
    LinkItem,
    /// The selected row in the document's link list.
    LinkActive,
    /// The link list's title row.
    LinkTitle,
    /// The text cursor in the editor. Painted over the cell the cursor names,
    /// including past the end of a line.
    Cursor,
    /// The span a visual-mode selection covers.
    Selection,
}

impl Role {
    /// Whether this role is a container marker emi prepends to every row of a
    /// block - a blockquote's `> `, a callout's bar - rather than content the
    /// document supplied. A row carrying nothing but markers is a spacer, and
    /// blank-row detection asks this rather than naming the roles itself.
    pub fn is_block_marker(self) -> bool {
        matches!(self, Role::BlockQuote | Role::Callout(_) | Role::Embed)
    }

    /// Whether this role is the one-off marker that opens a block: a list
    /// bullet or number, a task checkbox, a footnote's number.
    ///
    /// Unlike a container marker it must not repeat - a bullet names one
    /// item, and a second one would invent an item the document does not
    /// have - but the width it takes belongs to every row of the block, so
    /// the rows after the first hang under the text instead of starting back
    /// at the margin.
    pub fn is_hanging_marker(self) -> bool {
        matches!(
            self,
            Role::ListBullet | Role::ListNumber | Role::TaskList | Role::FootnoteDef
        )
    }
}

/// One styled run of text in a rendered row.
#[derive(Debug, Clone)]
pub struct Span {
    pub role: Role,
    pub text: String,
}

impl Span {
    pub fn new(role: Role, text: impl Into<String>) -> Self {
        Self {
            role,
            text: text.into(),
        }
    }
}

/// Push a role-tagged run onto a span list, merging into a previous run of the
/// same role. Shared by the renderer, the layout wrapper, and table cells.
pub(crate) fn push_span(spans: &mut Vec<Span>, role: Role, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.role == role
    {
        last.text.push_str(text);
        return;
    }
    spans.push(Span::new(role, text));
}

/// One display row of the rendered document: a sequence of role-tagged runs
/// plus the 1-based source line it came from. `blank` marks vertical spacer
/// rows, which may still carry a blockquote marker but hold no content.
/// `fixed` marks rows that must never soft-wrap (code, tables, rules,
/// frontmatter) - they scroll horizontally instead.
#[derive(Debug, Clone)]
pub struct Row {
    pub spans: Vec<Span>,
    pub source_line: usize,
    pub blank: bool,
    pub fixed: bool,
}

/// An entry in the document's heading index, built during parse so the outline
/// (milestone 2) does not need to re-scan.
#[derive(Debug, Clone)]
pub struct HeadingEntry {
    pub level: u8,
    pub text: String,
    pub source_line: usize,
    pub row_index: usize,
}

/// A link found during parse: the visible text, its raw target (as written),
/// and the 1-based source line it sits on. Covers CommonMark links,
/// autolinks and `[[wikilinks]]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkEntry {
    pub text: String,
    pub target: String,
    pub source_line: usize,
}

/// A footnote: the name as written, the number it renders as, the display
/// rows its references sit on, and the row its definition starts on.
///
/// Both sides are recorded because the jump works in both directions. A
/// footnote referenced twice has two reference rows and one definition;
/// `definition_row` is an `Option` only for safety, since comrak drops a
/// definition nothing refers to and a reference with no definition never
/// parses as a reference at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootnoteEntry {
    pub name: String,
    pub number: u32,
    pub reference_rows: Vec<usize>,
    pub definition_row: Option<usize>,
}

/// An image, which emi renders as a placeholder rather than pixels: the alt
/// text as written, the path or URL it points at, and the display row the
/// placeholder sits on so a reveal can start from what is on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageEntry {
    pub alt: String,
    pub target: String,
    pub row: usize,
}

/// The finished render: display rows, the heading index, the source lines
/// (search and diagnostics match against these stored bytes), and whether a
/// frontmatter block was detected.
#[derive(Debug, Clone)]
pub struct RenderedDoc {
    pub rows: Vec<Row>,
    pub headings: Vec<HeadingEntry>,
    pub links: Vec<LinkEntry>,
    pub total_source_lines: usize,
    pub source_lines: Vec<String>,
    pub has_frontmatter: bool,
    pub footnotes: Vec<FootnoteEntry>,
    pub images: Vec<ImageEntry>,
}

impl RenderedDoc {
    /// Where a footnote jump from logical row `from` lands.
    ///
    /// The first footnote row at or below `from` decides, whether it is a
    /// reference or a definition, and the jump goes to its counterpart. That
    /// single rule is what makes the jump reverse itself: landing on a
    /// definition puts that definition at the top of the pane, so the next
    /// press sees it first and goes back.
    pub fn footnote_jump(&self, from: usize) -> Option<usize> {
        let mut best: Option<(usize, usize)> = None;
        let mut consider = |here: usize, target: usize| {
            if here < from {
                return;
            }
            if best.is_none_or(|(seen, _)| here < seen) {
                best = Some((here, target));
            }
        };
        for note in &self.footnotes {
            let Some(definition) = note.definition_row else {
                continue;
            };
            for &reference in &note.reference_rows {
                consider(reference, definition);
            }
            if let Some(&first_reference) = note.reference_rows.first() {
                consider(definition, first_reference);
            }
        }
        best.map(|(_, target)| target)
    }
}

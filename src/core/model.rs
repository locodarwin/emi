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
    OutlineActive,
    Diagnostic,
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
}

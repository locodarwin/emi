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

/// One display row of the rendered document: a sequence of role-tagged runs
/// plus the 1-based source line it came from. `blank` marks vertical spacer
/// rows, which may still carry a blockquote marker but hold no content.
#[derive(Debug, Clone)]
pub struct Row {
    pub spans: Vec<Span>,
    pub source_line: usize,
    pub blank: bool,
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

/// The finished render: display rows, the heading index, and a count of source
/// lines for status and future editing work.
#[derive(Debug, Clone)]
pub struct RenderedDoc {
    pub rows: Vec<Row>,
    pub headings: Vec<HeadingEntry>,
    pub total_source_lines: usize,
}

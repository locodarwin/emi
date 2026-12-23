//! The built-in palettes and the theme that resolves a role to a style.
//!
//! A theme is a table of colors and attributes, one entry per semantic role.
//! Colors are written as hex - that is how palettes are written - and reduced
//! to the terminal's actual depth once, when the theme is built, rather than
//! per span per frame.
//!
//! Three ship:
//!
//! - `Default` is the Catppuccin Mocha dark palette, which is what emi has
//!   always looked like, only written down as the hex it always meant.
//! - `Light` is Catppuccin Latte. It paints its own page, so it is light on a
//!   dark terminal too. Its dark-background choices (a blue status bar,
//!   reverse-video selections) are re-picked rather than reused.
//! - `Minimal` uses no color at all, only weight and style, so it inherits
//!   whatever the terminal's own foreground is and cannot clash with it.
//!
//! Nothing here parses markdown or reads a file.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};

use crate::core::color::{self, Depth};
use crate::core::config::ThemeName;
use crate::core::export;
use crate::core::model::{CalloutKind, Role};

/// One role's color and attributes, before the terminal's depth is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spec {
    fg: Option<u32>,
    bg: Option<u32>,
    bold: bool,
    italic: bool,
    underlined: bool,
    crossed_out: bool,
    reversed: bool,
}

impl Spec {
    /// Just a foreground color.
    const fn fg(hex: u32) -> Spec {
        Spec {
            fg: Some(hex),
            bg: None,
            bold: false,
            italic: false,
            underlined: false,
            crossed_out: false,
            reversed: false,
        }
    }

    const fn fg_bold(hex: u32) -> Spec {
        Spec {
            bold: true,
            ..Spec::fg(hex)
        }
    }

    const fn fg_italic(hex: u32) -> Spec {
        Spec {
            italic: true,
            ..Spec::fg(hex)
        }
    }

    const fn on(fg: u32, bg: u32) -> Spec {
        Spec {
            bg: Some(bg),
            ..Spec::fg(fg)
        }
    }

    const fn on_bold(fg: u32, bg: u32) -> Spec {
        Spec {
            bold: true,
            ..Spec::on(fg, bg)
        }
    }

    const fn crossed(hex: u32) -> Spec {
        Spec {
            crossed_out: true,
            ..Spec::fg(hex)
        }
    }

    const fn underlined(hex: u32) -> Spec {
        Spec {
            underlined: true,
            ..Spec::fg(hex)
        }
    }

    const fn fg_bold_underlined(hex: u32) -> Spec {
        Spec {
            underlined: true,
            ..Spec::fg_bold(hex)
        }
    }

    /// Underlined, in the terminal's own color.
    const fn underline() -> Spec {
        Spec {
            underlined: true,
            ..Spec::plain()
        }
    }

    const fn crossed_plain() -> Spec {
        Spec {
            crossed_out: true,
            ..Spec::plain()
        }
    }

    const fn bold_underline() -> Spec {
        Spec {
            bold: true,
            ..Spec::underline()
        }
    }

    const fn reversed() -> Spec {
        Spec {
            fg: None,
            bg: None,
            bold: false,
            italic: false,
            underlined: false,
            crossed_out: false,
            reversed: true,
        }
    }

    /// No color and no weight: the terminal's own foreground.
    const fn plain() -> Spec {
        Spec {
            fg: None,
            bg: None,
            bold: false,
            italic: false,
            underlined: false,
            crossed_out: false,
            reversed: false,
        }
    }

    const fn bold() -> Spec {
        Spec {
            bold: true,
            ..Spec::plain()
        }
    }

    const fn italic() -> Spec {
        Spec {
            italic: true,
            ..Spec::plain()
        }
    }

    /// Resolve to a concrete ratatui style at the terminal's depth.
    fn resolve(&self, depth: Depth) -> Style {
        let mut style = Style::default();
        if let Some(hex) = self.fg {
            style = style.fg(to_color(hex, depth));
        }
        if let Some(hex) = self.bg {
            style = style.bg(to_color(hex, depth));
        }
        let mut modifiers = Modifier::empty();
        if self.bold {
            modifiers |= Modifier::BOLD;
        }
        if self.italic {
            modifiers |= Modifier::ITALIC;
        }
        if self.underlined {
            modifiers |= Modifier::UNDERLINED;
        }
        if self.crossed_out {
            modifiers |= Modifier::CROSSED_OUT;
        }
        if self.reversed {
            modifiers |= Modifier::REVERSED;
        }
        style.add_modifier(modifiers)
    }
}

/// A 24-bit palette color reduced to what the terminal can show.
fn to_color(hex: u32, depth: Depth) -> Color {
    let (red, green, blue) = color::hex(hex);
    match depth {
        Depth::TrueColor => Color::Rgb(red, green, blue),
        Depth::Ansi256 => Color::Indexed(color::nearest_256(red, green, blue)),
        Depth::Ansi16 => Color::Indexed(color::nearest_16(red, green, blue)),
    }
}

/// The roles that carry colors, in a fixed order.
///
/// `Theme::style` maps a [`Role`] onto a slot here, and the match is
/// exhaustive over `Role`, so adding a role is a compile error rather than a
/// silently unstyled one. `every_role_has_a_style` checks the other direction:
/// that no slot in the table is unreachable.
const SLOTS: &[Role] = &[
    Role::Plain,
    Role::Heading(1),
    Role::Heading(2),
    Role::Heading(3),
    Role::Heading(4),
    Role::Heading(5),
    Role::Heading(6),
    Role::Emphasis,
    Role::Strong,
    Role::InlineCode,
    Role::CodeBlock,
    Role::BlockQuote,
    Role::Callout(CalloutKind::Note),
    Role::Callout(CalloutKind::Tip),
    Role::Callout(CalloutKind::Important),
    Role::Callout(CalloutKind::Warning),
    Role::Callout(CalloutKind::Caution),
    Role::CalloutTitle(CalloutKind::Note),
    Role::CalloutTitle(CalloutKind::Tip),
    Role::CalloutTitle(CalloutKind::Important),
    Role::CalloutTitle(CalloutKind::Warning),
    Role::CalloutTitle(CalloutKind::Caution),
    Role::Embed,
    Role::Footnote,
    Role::FootnoteDef,
    Role::Math,
    Role::CodeKeyword,
    Role::CodeString,
    Role::CodeComment,
    Role::CodeNumber,
    Role::CodeMeta,
    Role::ListBullet,
    Role::ListNumber,
    Role::Link,
    Role::ImagePlaceholder,
    Role::ThematicBreak,
    Role::Strikethrough,
    Role::TaskList,
    Role::Frontmatter,
    Role::Table,
    Role::TableHeader,
    Role::Match,
    Role::Prompt,
    Role::OutlineItem,
    Role::OutlineActive,
    Role::OutlineCurrent,
    Role::Diagnostic,
    Role::StatusLine,
    Role::Border,
    Role::BorderFocus,
    Role::PaneTitle,
    Role::StatusBar,
    Role::ModeRead,
    Role::ModeEdit,
    Role::ModePanel,
    Role::Tab,
    Role::TabActive,
    Role::Picker,
    Role::PickerActive,
    Role::BrowserDir,
    Role::BrowserFile,
    Role::BrowserOther,
    Role::BrowserActive,
    Role::BrowserTitle,
    Role::LinkItem,
    Role::LinkActive,
    Role::LinkTitle,
    Role::Cursor,
    Role::Selection,
];

/// The index into [`SLOTS`] for a role, or `None` for roles that do not carry
/// a color of their own.
fn slot(role: Role) -> Option<usize> {
    let wanted = match role {
        Role::Plain => Role::Plain,
        Role::Heading(level) => Role::Heading(level.clamp(1, 6)),
        Role::Emphasis => Role::Emphasis,
        Role::Strong => Role::Strong,
        Role::InlineCode => Role::InlineCode,
        Role::CodeBlock => Role::CodeBlock,
        Role::BlockQuote => Role::BlockQuote,
        Role::Callout(kind) => Role::Callout(kind),
        Role::CalloutTitle(kind) => Role::CalloutTitle(kind),
        Role::Embed => Role::Embed,
        Role::Footnote => Role::Footnote,
        Role::FootnoteDef => Role::FootnoteDef,
        Role::Math => Role::Math,
        Role::CodeKeyword => Role::CodeKeyword,
        Role::CodeString => Role::CodeString,
        Role::CodeComment => Role::CodeComment,
        Role::CodeNumber => Role::CodeNumber,
        Role::CodeMeta => Role::CodeMeta,
        Role::ListBullet => Role::ListBullet,
        Role::ListNumber => Role::ListNumber,
        Role::Link => Role::Link,
        Role::ImagePlaceholder => Role::ImagePlaceholder,
        Role::ThematicBreak => Role::ThematicBreak,
        Role::Strikethrough => Role::Strikethrough,
        Role::TaskList => Role::TaskList,
        Role::Frontmatter => Role::Frontmatter,
        Role::Table => Role::Table,
        Role::TableHeader => Role::TableHeader,
        Role::Match => Role::Match,
        Role::Prompt => Role::Prompt,
        Role::OutlineItem => Role::OutlineItem,
        Role::OutlineActive => Role::OutlineActive,
        Role::OutlineCurrent => Role::OutlineCurrent,
        Role::Diagnostic => Role::Diagnostic,
        Role::StatusLine => Role::StatusLine,
        Role::Border => Role::Border,
        Role::BorderFocus => Role::BorderFocus,
        Role::PaneTitle => Role::PaneTitle,
        Role::StatusBar => Role::StatusBar,
        Role::ModeRead => Role::ModeRead,
        Role::ModeEdit => Role::ModeEdit,
        Role::ModePanel => Role::ModePanel,
        Role::Tab => Role::Tab,
        Role::TabActive => Role::TabActive,
        Role::Picker => Role::Picker,
        Role::PickerActive => Role::PickerActive,
        Role::BrowserDir => Role::BrowserDir,
        Role::BrowserFile => Role::BrowserFile,
        Role::BrowserOther => Role::BrowserOther,
        Role::BrowserActive => Role::BrowserActive,
        Role::BrowserTitle => Role::BrowserTitle,
        Role::LinkItem => Role::LinkItem,
        Role::LinkActive => Role::LinkActive,
        Role::LinkTitle => Role::LinkTitle,
        Role::Cursor => Role::Cursor,
        Role::Selection => Role::Selection,
    };
    SLOTS.iter().position(|candidate| *candidate == wanted)
}

/// Catppuccin Mocha, the palette emi has always used.
const MOCHA: &[Spec] = &[
    Spec::fg(0xcdd6f4), // Plain
    // Headings are colours the prose never wears (milestone 19): peach for
    // the top two levels, mauve below, every one bold, level one
    // underlined. Before this, level two was a grey a shade off the body
    // text and level three a lavender a shade off it, and bold was all
    // that told a heading from its paragraph.
    Spec::fg_bold_underlined(0xfab387), // Heading 1
    Spec::fg_bold(0xfab387),            // Heading 2
    Spec::fg_bold(0xcba6f7),            // Heading 3
    Spec::fg_bold(0xcba6f7),            // Heading 4
    Spec::fg_bold(0xcba6f7),            // Heading 5
    Spec::fg_bold(0xcba6f7),            // Heading 6
    Spec::fg_italic(0xf9e2af),          // Emphasis
    Spec::fg_bold(0xf9e2af),            // Strong
    Spec::fg(0xa6e3a1),                 // InlineCode
    Spec::fg(0xa6e3a1),                 // CodeBlock
    Spec::fg(0x6c7086),                 // BlockQuote
    Spec::fg(0x89b4fa),                 // Callout Note
    Spec::fg(0xa6e3a1),                 // Callout Tip
    Spec::fg(0xcba6f7),                 // Callout Important
    Spec::fg(0xf9e2af),                 // Callout Warning
    Spec::fg(0xf38ba8),                 // Callout Caution
    Spec::fg_bold(0x89b4fa),            // CalloutTitle Note
    Spec::fg_bold(0xa6e3a1),            // CalloutTitle Tip
    Spec::fg_bold(0xcba6f7),            // CalloutTitle Important
    Spec::fg_bold(0xf9e2af),            // CalloutTitle Warning
    Spec::fg_bold(0xf38ba8),            // CalloutTitle Caution
    Spec::fg(0x74c7ec),                 // Embed
    Spec::fg(0x9399b2),                 // Footnote
    Spec::fg(0x9399b2),                 // FootnoteDef
    Spec::fg(0x94e2d5),                 // Math
    Spec::fg(0xcba6f7),                 // CodeKeyword
    Spec::fg(0xf9e2af),                 // CodeString
    Spec::fg_italic(0x6c7086),          // CodeComment
    Spec::fg(0xfab387),                 // CodeNumber
    Spec::fg(0xf5c2e7),                 // CodeMeta
    Spec::fg(0x89b4fa),                 // ListBullet
    Spec::fg(0x89b4fa),                 // ListNumber
    Spec::underlined(0x89dceb),         // Link
    Spec::fg(0xcba6f7),                 // ImagePlaceholder
    Spec::fg(0x585b70),                 // ThematicBreak
    Spec::crossed(0x6c7086),            // Strikethrough
    Spec::fg(0x89dceb),                 // TaskList
    Spec::fg_italic(0x6c7086),          // Frontmatter
    Spec::fg(0x6c7086),                 // Table
    Spec::fg_bold(0x89dceb),            // TableHeader
    Spec::on(0x11111b, 0xf9e2af),       // Match
    Spec::on(0x11111b, 0x89b4fa),       // Prompt
    Spec::fg(0x7f849c),                 // OutlineItem
    Spec::on_bold(0x11111b, 0x89b4fa),  // OutlineActive
    Spec::on(0xcdd6f4, 0x25262f),       // OutlineCurrent
    Spec::fg(0xf38ba8),                 // Diagnostic
    Spec::on_bold(0xcdd6f4, 0x45475a),  // StatusLine
    Spec::fg(0x45475a),                 // Border
    Spec::fg(0x89b4fa),                 // BorderFocus
    Spec::on(0x7f849c, 0x25262f),       // PaneTitle
    Spec::on(0xcdd6f4, 0x25262f),       // StatusBar
    Spec::on_bold(0x11111b, 0x89b4fa),  // ModeRead
    Spec::on_bold(0x11111b, 0xa6e3a1),  // ModeEdit
    Spec::on_bold(0x11111b, 0xfab387),  // ModePanel
    Spec::fg(0x6c7086),                 // Tab
    Spec::on_bold(0x11111b, 0x89b4fa),  // TabActive
    Spec::plain(),                      // Picker
    Spec::on_bold(0x11111b, 0x89b4fa),  // PickerActive
    Spec::fg_bold(0x89b4fa),            // BrowserDir
    Spec::fg(0xbac2de),                 // BrowserFile
    Spec::fg(0x6c7086),                 // BrowserOther
    Spec::on_bold(0x11111b, 0x89b4fa),  // BrowserActive
    Spec::fg_bold(0x89dceb),            // BrowserTitle
    Spec::fg(0x89b4fa),                 // LinkItem
    Spec::on_bold(0x11111b, 0x89b4fa),  // LinkActive
    Spec::fg_bold(0x89dceb),            // LinkTitle
    Spec::reversed(),                   // Cursor
    Spec::on(0xcdd6f4, 0x45475a),       // Selection
];

/// The light theme's page: Latte's text on its base.
const LATTE_PAGE: Spec = Spec::on(0x4c4f69, 0xeff1f5);

/// Catppuccin Latte.
///
/// The dark palette's inversions are not reused: the status bar was blue with
/// white text, which is a dark-background choice. Here it is a pale surface
/// with dark text, and the selection is a mid tint rather than reverse video,
/// which on a light background would put dark cells on dark text.
const LATTE: &[Spec] = &[
    Spec::fg(0x4c4f69), // Plain
    // Mauve for the top two levels, pink below; the light theme's strong
    // text is an orange, so peach would not do here.
    Spec::fg_bold_underlined(0x8839ef), // Heading 1
    Spec::fg_bold(0x8839ef),            // Heading 2
    Spec::fg_bold(0xea76cb),            // Heading 3
    Spec::fg_bold(0xea76cb),            // Heading 4
    Spec::fg_bold(0xea76cb),            // Heading 5
    Spec::fg_bold(0xea76cb),            // Heading 6
    Spec::fg_italic(0xb4630a),          // Emphasis
    Spec::fg_bold(0xb4630a),            // Strong
    Spec::fg(0x40a02b),                 // InlineCode
    Spec::fg(0x40a02b),                 // CodeBlock
    Spec::fg(0x8c8fa1),                 // BlockQuote
    Spec::fg(0x1e66f5),                 // Callout Note
    Spec::fg(0x40a02b),                 // Callout Tip
    Spec::fg(0x8839ef),                 // Callout Important
    Spec::fg(0xdf8e1d),                 // Callout Warning
    Spec::fg(0xd20f39),                 // Callout Caution
    Spec::fg_bold(0x1e66f5),            // CalloutTitle Note
    Spec::fg_bold(0x40a02b),            // CalloutTitle Tip
    Spec::fg_bold(0x8839ef),            // CalloutTitle Important
    Spec::fg_bold(0xdf8e1d),            // CalloutTitle Warning
    Spec::fg_bold(0xd20f39),            // CalloutTitle Caution
    Spec::fg(0x209fb5),                 // Embed
    Spec::fg(0x7c7f93),                 // Footnote
    Spec::fg(0x7c7f93),                 // FootnoteDef
    Spec::fg(0x179299),                 // Math
    Spec::fg(0x8839ef),                 // CodeKeyword
    Spec::fg(0xdf8e1d),                 // CodeString
    Spec::fg_italic(0x9ca0b0),          // CodeComment
    Spec::fg(0xfe640b),                 // CodeNumber
    Spec::fg(0xea76cb),                 // CodeMeta
    Spec::fg(0x1e66f5),                 // ListBullet
    Spec::fg(0x1e66f5),                 // ListNumber
    Spec::underlined(0x179299),         // Link
    Spec::fg(0x8839ef),                 // ImagePlaceholder
    Spec::fg(0x9ca0b0),                 // ThematicBreak
    Spec::crossed(0x8c8fa1),            // Strikethrough
    Spec::fg(0x179299),                 // TaskList
    Spec::fg_italic(0x8c8fa1),          // Frontmatter
    Spec::fg(0x8c8fa1),                 // Table
    Spec::fg_bold(0x179299),            // TableHeader
    Spec::on(0x4c4f69, 0xf9e2af),       // Match
    Spec::on(0xffffff, 0x1e66f5),       // Prompt
    Spec::fg(0x6c6f85),                 // OutlineItem
    Spec::on_bold(0x4c4f69, 0xb4befe),  // OutlineActive
    Spec::on(0x4c4f69, 0xe6e9ef),       // OutlineCurrent
    Spec::fg(0xd20f39),                 // Diagnostic
    Spec::on_bold(0x4c4f69, 0xccd0da),  // StatusLine
    Spec::fg(0xbcc0cc),                 // Border
    Spec::fg(0x1e66f5),                 // BorderFocus
    Spec::on(0x6c6f85, 0xe6e9ef),       // PaneTitle
    Spec::on(0x4c4f69, 0xe6e9ef),       // StatusBar
    Spec::on_bold(0x4c4f69, 0xb4befe),  // ModeRead
    Spec::on_bold(0xffffff, 0x40a02b),  // ModeEdit
    Spec::on_bold(0xffffff, 0xc2410c),  // ModePanel
    Spec::fg(0x9ca0b0),                 // Tab
    Spec::on_bold(0x4c4f69, 0xb4befe),  // TabActive
    Spec::plain(),                      // Picker
    Spec::on_bold(0x4c4f69, 0xb4befe),  // PickerActive
    Spec::fg_bold(0x1e66f5),            // BrowserDir
    Spec::fg(0x5c5f77),                 // BrowserFile
    Spec::fg(0x8c8fa1),                 // BrowserOther
    Spec::on_bold(0x4c4f69, 0xb4befe),  // BrowserActive
    Spec::fg_bold(0x179299),            // BrowserTitle
    Spec::fg(0x1e66f5),                 // LinkItem
    Spec::on_bold(0x4c4f69, 0xb4befe),  // LinkActive
    Spec::fg_bold(0x179299),            // LinkTitle
    Spec::reversed(),                   // Cursor
    Spec::on(0x4c4f69, 0xbcc0cc),       // Selection
];

/// No color at all, only weight and style.
///
/// Everything inherits the terminal's own foreground, which means this theme
/// cannot clash with whatever color scheme is in force. The interactive bars
/// still need *some* way to stand out, and reverse video does that in any
/// scheme.
const MINIMAL: &[Spec] = &[
    Spec::plain(),          // Plain
    Spec::bold_underline(), // Heading 1
    Spec::bold(),           // Heading 2
    Spec::bold(),           // Heading 3
    Spec::bold(),           // Heading 4
    Spec::bold(),           // Heading 5
    Spec::bold(),           // Heading 6
    Spec::italic(),         // Emphasis
    Spec::bold(),           // Strong
    Spec::plain(),          // InlineCode
    Spec::plain(),          // CodeBlock
    Spec::italic(),         // BlockQuote
    // The five callout kinds cannot differ by color in a theme that has
    // none. They do not need to: the bar says "callout" and the title row
    // spells out which one, which is the distinction a reader actually reads.
    Spec::plain(),  // Callout Note
    Spec::plain(),  // Callout Tip
    Spec::plain(),  // Callout Important
    Spec::plain(),  // Callout Warning
    Spec::plain(),  // Callout Caution
    Spec::bold(),   // CalloutTitle Note
    Spec::bold(),   // CalloutTitle Tip
    Spec::bold(),   // CalloutTitle Important
    Spec::bold(),   // CalloutTitle Warning
    Spec::bold(),   // CalloutTitle Caution
    Spec::plain(),  // Embed
    Spec::plain(),  // Footnote
    Spec::plain(),  // FootnoteDef
    Spec::italic(), // Math
    // A theme with no color cannot carry five token classes, and inventing
    // a fifth attribute for one would be worse than saying less: bold for
    // the two that announce structure, italic for the aside, nothing for the
    // literals, which the surrounding syntax already sets off.
    Spec::bold(),          // CodeKeyword
    Spec::plain(),         // CodeString
    Spec::italic(),        // CodeComment
    Spec::plain(),         // CodeNumber
    Spec::bold(),          // CodeMeta
    Spec::plain(),         // ListBullet
    Spec::plain(),         // ListNumber
    Spec::underline(),     // Link
    Spec::italic(),        // ImagePlaceholder
    Spec::plain(),         // ThematicBreak
    Spec::crossed_plain(), // Strikethrough
    Spec::plain(),         // TaskList
    Spec::italic(),        // Frontmatter
    Spec::plain(),         // Table
    Spec::bold(),          // TableHeader
    Spec::reversed(),      // Match
    Spec::reversed(),      // Prompt
    Spec::plain(),         // OutlineItem
    Spec::reversed(),      // OutlineActive
    Spec::bold(),          // OutlineCurrent
    Spec::bold(),          // Diagnostic
    Spec::reversed(),      // StatusLine
    Spec::plain(),         // Border
    Spec::bold(),          // BorderFocus
    // A line from edge to edge, which is what parts two stacked windows.
    Spec::underline(), // PaneTitle
    Spec::reversed(),  // StatusBar
    Spec::reversed(),  // ModeRead
    Spec::reversed(),  // ModeEdit
    Spec::reversed(),  // ModePanel
    Spec::italic(),    // Tab
    Spec::reversed(),  // TabActive
    Spec::plain(),     // Picker
    Spec::reversed(),  // PickerActive
    Spec::bold(),      // BrowserDir
    Spec::plain(),     // BrowserFile
    Spec::plain(),     // BrowserOther
    Spec::reversed(),  // BrowserActive
    Spec::bold(),      // BrowserTitle
    Spec::plain(),     // LinkItem
    Spec::reversed(),  // LinkActive
    Spec::bold(),      // LinkTitle
    Spec::reversed(),  // Cursor
    Spec::reversed(),  // Selection
];

/// Resolves semantic roles to concrete styles for one palette and depth.
#[derive(Debug, Clone)]
pub struct Theme {
    styles: Vec<Style>,
    /// What a cell with no color of its own is painted in, for a theme that
    /// does not leave that to the terminal.
    page: Option<Style>,
    name: ThemeName,
    depth: Depth,
}

impl Theme {
    /// Build a theme, reducing every color to `depth` once.
    pub fn new(name: ThemeName, depth: Depth) -> Theme {
        let table = match name {
            ThemeName::Default => MOCHA,
            ThemeName::Light => LATTE,
            ThemeName::Minimal => MINIMAL,
        };
        // Dark text needs a light page, whatever the terminal's is. The
        // other two are at home on the one most terminals have.
        let page = (name == ThemeName::Light).then(|| LATTE_PAGE.resolve(depth));
        Theme {
            styles: table.iter().map(|spec| spec.resolve(depth)).collect(),
            page,
            name,
            depth,
        }
    }

    /// The theme's name.
    pub fn name(&self) -> ThemeName {
        self.name
    }

    /// The depth its colors were reduced to.
    pub fn depth(&self) -> Depth {
        self.depth
    }

    /// Give every cell still in the terminal's own colors the theme's page
    /// instead. Run last, over a whole painted screen.
    pub fn paint_page(&self, buf: &mut Buffer) {
        let Some(page) = self.page else {
            return;
        };
        for cell in &mut buf.content {
            if cell.fg == Color::Reset {
                cell.fg = page.fg.unwrap_or_default();
            }
            if cell.bg == Color::Reset {
                cell.bg = page.bg.unwrap_or_default();
            }
        }
    }

    /// The style for a role.
    pub fn style(&self, role: Role) -> Style {
        slot(role).map_or_else(Style::default, |index| {
            self.styles.get(index).copied().unwrap_or_default()
        })
    }
}

impl Default for Theme {
    /// The dark theme at full color depth.
    ///
    /// Deliberately **not** `detect_depth()`. A `Default` that reads the
    /// environment gives a different theme on a terminal that reports eight
    /// colors than on one that reports sixteen million, which made every
    /// test and every golden screen built on it depend on the terminal the
    /// suite happened to run in: green on a developer's machine and red in
    /// CI, which is where it was caught. Detection belongs at startup, where
    /// `App` already calls it explicitly and once.
    fn default() -> Self {
        Theme::new(ThemeName::Default, Depth::TrueColor)
    }
}

/// Ask the terminal how much color it has.
///
/// Called once at startup rather than per style. crossterm returns
/// `u16::MAX` for a 24-bit terminal, and reports the count through the
/// `COLORTERM`/`TERM` conventions it parses.
pub fn detect_depth() -> Depth {
    Depth::from_count(crossterm::style::available_color_count())
}

/// The stylesheet an exported HTML file carries, built from this theme.
///
/// Takes a name rather than a built [`Theme`] so it can resolve its own at
/// full color depth: the reader's theme may have been reduced to sixteen
/// colors for the terminal it is painting, and a page in a browser has no
/// such limit. The same reason the reader builds its theme once at startup
/// is the reason this one does not reuse it.
///
/// Color and attributes both come from the palette, so the three themes
/// export as themselves - `minimal` exports black on white with bold and
/// italic and no color at all, which is what it is.
pub fn css(name: ThemeName) -> String {
    let theme = Theme::new(name, Depth::TrueColor);
    let (page, code_bg) = page_colours(name);
    let scheme = match name {
        ThemeName::Default => "dark",
        ThemeName::Light | ThemeName::Minimal => "light",
    };
    let mut out = String::new();

    out.push_str(&format!(":root {{ color-scheme: {scheme}; }}\n"));
    out.push_str(&format!(
        "body {{ margin: 0; background: {page}; {}\
         font-family: -apple-system, \"Segoe UI\", Roboto, \"Helvetica Neue\", Arial, sans-serif; \
         font-size: 16px; line-height: 1.6; }}\n",
        decl(&theme, Role::Plain)
    ));
    out.push_str("main { max-width: 46em; margin: 0 auto; padding: 2.5rem 1.5rem 4rem; }\n");
    for level in 1..=6u8 {
        out.push_str(&format!(
            "h{level} {{ {}line-height: 1.25; }}\n",
            decl(&theme, Role::Heading(level))
        ));
    }
    out.push_str(&format!("a {{ {}}}\n", decl(&theme, Role::Link)));
    out.push_str(&format!("em {{ {}}}\n", decl(&theme, Role::Emphasis)));
    out.push_str(&format!("strong {{ {}}}\n", decl(&theme, Role::Strong)));
    out.push_str(&format!("del {{ {}}}\n", decl(&theme, Role::Strikethrough)));
    out.push_str(
        "code, pre, kbd { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, \
         \"Liberation Mono\", monospace; font-size: 0.9em; }\n",
    );
    out.push_str(&format!("code {{ {}}}\n", decl(&theme, Role::InlineCode)));
    out.push_str(&format!(
        "pre {{ {}background: {code_bg}; padding: 0.75rem 1rem; border-radius: 4px; \
         overflow-x: auto; }}\n",
        decl(&theme, Role::CodeBlock)
    ));
    out.push_str("pre code { color: inherit; background: none; font-size: 1em; }\n");
    out.push_str(&format!(
        "blockquote {{ {}margin: 1rem 0; padding: 0 1rem; border-left: 3px solid currentColor; }}\n",
        decl(&theme, Role::BlockQuote)
    ));
    out.push_str(&format!(
        "li::marker {{ {}}}\n",
        decl(&theme, Role::ListBullet)
    ));
    out.push_str(&format!(
        "ol li::marker {{ {}}}\n",
        decl(&theme, Role::ListNumber)
    ));
    out.push_str("ul.contains-task-list { list-style: none; padding-left: 1rem; }\n");
    out.push_str("table { border-collapse: collapse; margin: 1rem 0; }\n");
    out.push_str(&format!(
        "th, td {{ border: 1px solid {}; padding: 0.3rem 0.7rem; }}\n",
        hex(&theme, Role::Table).unwrap_or_else(|| "currentColor".to_string())
    ));
    out.push_str(&format!("th {{ {}}}\n", decl(&theme, Role::TableHeader)));
    out.push_str(&format!(
        "hr {{ border: 0; border-top: 1px solid {}; margin: 2rem 0; }}\n",
        hex(&theme, Role::ThematicBreak).unwrap_or_else(|| "currentColor".to_string())
    ));
    out.push_str(&format!(
        "[data-math-style] {{ {}}}\n",
        decl(&theme, Role::Math)
    ));
    out.push_str(&format!(
        "section.footnotes {{ {}font-size: 0.9em; border-top: 1px solid currentColor; \
         margin-top: 2.5rem; padding-top: 0.5rem; }}\n",
        decl(&theme, Role::Footnote)
    ));
    out.push_str("img { max-width: 100%; }\n");

    // Callouts: comrak writes `markdown-alert markdown-alert-<kind>` with a
    // `markdown-alert-title` paragraph inside, which is the convention
    // GitHub set and every other renderer of these follows.
    out.push_str(
        ".markdown-alert { margin: 1rem 0; padding: 0.3rem 1rem; \
         border-left: 4px solid currentColor; }\n",
    );
    for (kind, class) in [
        (CalloutKind::Note, "note"),
        (CalloutKind::Tip, "tip"),
        (CalloutKind::Important, "important"),
        (CalloutKind::Warning, "warning"),
        (CalloutKind::Caution, "caution"),
    ] {
        // The bar and nothing else. Setting the kind's color outright
        // would tint the callout's prose with it, which is not what the
        // reader does: there the bar is a column of its own.
        out.push_str(&format!(
            ".markdown-alert-{class} {{ border-left-color: {}; }}\n",
            hex(&theme, Role::Callout(kind)).unwrap_or_else(|| "currentColor".to_string())
        ));
        out.push_str(&format!(
            ".markdown-alert-{class} .markdown-alert-title {{ {}margin: 0.4rem 0; }}\n",
            decl(&theme, Role::CalloutTitle(kind))
        ));
    }

    // The code token classes, from the one table the highlighter writes.
    for (role, class) in export::TOKEN_CLASSES {
        out.push_str(&format!(".{class} {{ {}}}\n", decl(&theme, *role)));
    }

    // A page meant for paper does not want a reading column inside a margin
    // inside a page margin.
    out.push_str("@media print { main { max-width: none; padding: 0; } }\n");
    out
}

/// The two colors an exported page needs that a terminal palette has no
/// reason to carry: the page itself, and the panel a code block sits on. A
/// terminal supplies its own background; a file has to bring one.
fn page_colours(name: ThemeName) -> (&'static str, &'static str) {
    match name {
        // Catppuccin's own base and mantle, for each of the two it comes from.
        ThemeName::Default => ("#1e1e2e", "#181825"),
        ThemeName::Light => ("#eff1f5", "#e6e9ef"),
        // No color anywhere else in this theme, and none here beyond the
        // paper and a shade to tell a block from the prose around it.
        ThemeName::Minimal => ("#ffffff", "#f2f2f2"),
    }
}

/// One role as CSS declarations: the color if the theme gives one, and
/// whatever attributes it carries. Ends with a space, or is empty.
fn decl(theme: &Theme, role: Role) -> String {
    let style = theme.style(role);
    let mut out = String::new();
    if let Some(color) = hex(theme, role) {
        out.push_str(&format!("color: {color}; "));
    }
    if style.add_modifier.contains(Modifier::BOLD) {
        out.push_str("font-weight: 700; ");
    }
    if style.add_modifier.contains(Modifier::ITALIC) {
        out.push_str("font-style: italic; ");
    }
    if style.add_modifier.contains(Modifier::UNDERLINED) {
        out.push_str("text-decoration: underline; ");
    }
    if style.add_modifier.contains(Modifier::CROSSED_OUT) {
        out.push_str("text-decoration: line-through; ");
    }
    out
}

/// A role's foreground as `#rrggbb`, or `None` where the theme gives none -
/// `minimal` gives none at all, and the page then inherits.
fn hex(theme: &Theme, role: Role) -> Option<String> {
    match theme.style(role).fg {
        Some(Color::Rgb(r, g, b)) => Some(format!("#{r:02x}{g:02x}{b:02x}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Depth, LATTE, MINIMAL, MOCHA, SLOTS, Theme, css, detect_depth, slot};
    use crate::core::config::ThemeName;
    use crate::core::export;
    use crate::core::model::Role;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::{Color, Modifier};

    #[test]
    fn the_light_theme_brings_its_page_and_the_others_do_not() {
        let screen = |name, depth| {
            let theme = Theme::new(name, depth);
            let mut buf = Buffer::empty(Rect::new(0, 0, 3, 1));
            buf.set_string(1, 0, "x", theme.style(Role::StatusBar));
            theme.paint_page(&mut buf);
            let bar = theme.style(Role::StatusBar);
            assert_eq!(buf[(1, 0)].bg, bar.bg.unwrap_or_default(), "{name:?}");
            (buf[(0, 0)].fg, buf[(0, 0)].bg)
        };
        let page = (Color::Rgb(0x4c, 0x4f, 0x69), Color::Rgb(0xef, 0xf1, 0xf5));
        assert_eq!(screen(ThemeName::Light, Depth::TrueColor), page);
        let (fg, bg) = screen(ThemeName::Light, Depth::Ansi256);
        assert!(fg != bg && bg != Color::Reset);
        for name in [ThemeName::Default, ThemeName::Minimal] {
            let own = (Color::Reset, Color::Reset);
            assert_eq!(screen(name, Depth::TrueColor), own, "{name:?}");
        }
    }

    #[test]
    fn the_minimal_theme_has_no_color_at_all() {
        for (spec, role) in MINIMAL.iter().zip(SLOTS) {
            assert_eq!((spec.fg, spec.bg), (None, None), "{role:?}");
        }
    }

    #[test]
    fn text_on_a_color_can_be_read() {
        let light = |hex: u32| -> f64 {
            let part = |shift: u32| {
                let c = f64::from(hex >> shift & 0xff) / 255.0;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
        };
        for (name, table) in [("dark", MOCHA), ("light", LATTE)] {
            for (spec, role) in table.iter().zip(SLOTS) {
                if let (Some(fg), Some(bg)) = (spec.fg, spec.bg) {
                    let (a, b) = (light(fg), light(bg));
                    let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                    assert!(ratio >= 3.0, "{name} {role:?}: {ratio:.1}");
                }
            }
        }
    }

    #[test]
    fn the_default_theme_does_not_depend_on_the_terminal() {
        // `Theme::default()` once called `detect_depth()`, so the same test
        // resolved RGB colors on a truecolor terminal and indexed ones under
        // `TERM=dumb`. Four CI runs failed on exactly that while the suite was
        // green locally. Detection stays at startup, where `App` does it.
        assert_eq!(Theme::default().depth(), Depth::TrueColor);
        assert_eq!(
            Theme::default().style(Role::Match),
            Theme::new(ThemeName::Default, Depth::TrueColor).style(Role::Match)
        );
    }

    #[test]
    fn every_role_resolves_in_every_theme() {
        for name in ThemeName::all() {
            let theme = Theme::new(name, Depth::TrueColor);
            for role in SLOTS {
                // Resolving must not panic and must not fall out of bounds;
                // a role with no slot resolves to the default, which is what
                // `every_slot_is_reachable` is there to catch.
                let _ = theme.style(*role);
                assert!(slot(*role).is_some(), "{role:?} has no slot in {name:?}");
            }
        }
    }

    #[test]
    fn every_slot_in_the_table_is_reachable() {
        // The other direction: a palette entry nobody can select is dead.
        for name in ThemeName::all() {
            let theme = Theme::new(name, Depth::TrueColor);
            let mut seen = vec![false; SLOTS.len()];
            for role in SLOTS {
                seen[slot(*role).expect("slot")] = true;
            }
            assert!(
                seen.iter().all(|hit| *hit),
                "an unreachable entry in {name:?}"
            );
            let _ = theme;
        }
    }

    #[test]
    fn the_palette_tables_are_the_same_size_as_the_slot_list() {
        // A short table would silently leave the tail of the theme default.
        assert_eq!(MOCHA.len(), SLOTS.len());
        assert_eq!(LATTE.len(), SLOTS.len());
        assert_eq!(MINIMAL.len(), SLOTS.len());
    }

    #[test]
    fn a_heading_is_bold_in_a_colour_the_prose_never_wears_and_level_one_is_underlined() {
        // Shawn, 2026-10-12: "there's nothing that indicates a heading
        // relative to other text". In the default theme level two was a
        // grey a shade off the body text. Every level in every colour
        // theme is now a colour no prose role uses.
        let prose = [
            Role::Plain,
            Role::Emphasis,
            Role::Strong,
            Role::InlineCode,
            Role::Link,
            Role::BlockQuote,
            Role::Strikethrough,
        ];
        for name in [ThemeName::Default, ThemeName::Light, ThemeName::Minimal] {
            let theme = Theme::new(name, Depth::TrueColor);
            for level in 1..=6u8 {
                let style = theme.style(Role::Heading(level));
                assert!(
                    style.add_modifier.contains(Modifier::BOLD),
                    "{name:?} heading {level} is bold"
                );
                if level == 1 {
                    assert!(
                        style.add_modifier.contains(Modifier::UNDERLINED),
                        "{name:?} heading 1 is underlined"
                    );
                }
                if name == ThemeName::Minimal {
                    continue;
                }
                for role in prose {
                    assert_ne!(
                        style.fg,
                        theme.style(role).fg,
                        "{name:?} heading {level} shares a colour with {role:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn heading_levels_beyond_six_clamp_rather_than_panic() {
        let theme = Theme::new(ThemeName::Default, Depth::TrueColor);
        assert_eq!(
            theme.style(Role::Heading(6)),
            theme.style(Role::Heading(99)),
        );
        assert_eq!(theme.style(Role::Heading(1)), theme.style(Role::Heading(0)));
    }

    #[test]
    fn the_default_theme_is_the_dark_one_emi_has_always_used() {
        let theme = Theme::new(ThemeName::Default, Depth::TrueColor);
        // Headings were LightBlue and bold through milestone 18; peach,
        // bold and underlined since milestone 19.
        assert_eq!(
            theme.style(Role::Heading(1)).fg,
            Some(Color::Rgb(0xfa, 0xb3, 0x87))
        );
        assert!(
            theme
                .style(Role::Heading(1))
                .add_modifier
                .contains(Modifier::BOLD)
        );
    }

    #[test]
    fn the_light_theme_inverts_its_interactive_bars() {
        let theme = Theme::new(ThemeName::Light, Depth::TrueColor);
        let status = theme.style(Role::TabActive);
        // A dark-background choice would be white on blue; on a light
        // background the text has to be the dark one.
        assert!(matches!(status.fg, Some(Color::Rgb(..))));
        let (r, g, b) = match status.fg {
            Some(Color::Rgb(r, g, b)) => (r, g, b),
            other => panic!("expected an rgb foreground, got {other:?}"),
        };
        assert!(
            r < 200 && g < 200 && b < 200,
            "light theme text is too light: {status:?}"
        );
    }

    #[test]
    fn the_minimal_theme_uses_its_own_foreground_rather_than_a_colour() {
        let theme = Theme::new(ThemeName::Minimal, Depth::TrueColor);
        // Body text carries no color at all, so it inherits the terminal's.
        assert_eq!(theme.style(Role::Plain).fg, None);
        assert_eq!(theme.style(Role::Plain).bg, None);
        // Structure still reads, through weight and style.
        assert!(
            theme
                .style(Role::Strong)
                .add_modifier
                .contains(Modifier::BOLD)
        );
        assert!(
            theme
                .style(Role::Emphasis)
                .add_modifier
                .contains(Modifier::ITALIC)
        );
        assert!(
            theme
                .style(Role::Link)
                .add_modifier
                .contains(Modifier::UNDERLINED)
        );
    }

    #[test]
    fn colour_is_dropped_at_lower_depths() {
        // The same palette color resolves to a truecolor value, a 256 index,
        // and a 16-color index, and the index is the nearest one rather than
        // a fixed guess.
        let heading = 0xfab387;
        let (r, g, b) = crate::core::color::hex(heading);

        let deep = Theme::new(ThemeName::Default, Depth::TrueColor);
        assert_eq!(deep.style(Role::Heading(1)).fg, Some(Color::Rgb(r, g, b)));

        let mid = Theme::new(ThemeName::Default, Depth::Ansi256);
        assert_eq!(
            mid.style(Role::Heading(1)).fg,
            Some(Color::Indexed(crate::core::color::nearest_256(r, g, b)))
        );

        let shallow = Theme::new(ThemeName::Default, Depth::Ansi16);
        assert_eq!(
            shallow.style(Role::Heading(1)).fg,
            Some(Color::Indexed(crate::core::color::nearest_16(r, g, b)))
        );
    }

    #[test]
    fn attributes_survive_colour_reduction() {
        for depth in [Depth::TrueColor, Depth::Ansi256, Depth::Ansi16] {
            let theme = Theme::new(ThemeName::Default, depth);
            assert!(
                theme
                    .style(Role::Strong)
                    .add_modifier
                    .contains(Modifier::BOLD)
            );
            assert!(
                theme
                    .style(Role::Cursor)
                    .add_modifier
                    .contains(Modifier::REVERSED)
            );
        }
    }

    #[test]
    fn every_built_in_theme_builds_at_every_depth() {
        for name in ThemeName::all() {
            for depth in [Depth::TrueColor, Depth::Ansi256, Depth::Ansi16] {
                let theme = Theme::new(name, depth);
                assert_eq!(theme.name(), name);
                assert_eq!(theme.depth(), depth);
                // A build that produced nothing would be silently unstyled.
                assert!(
                    theme
                        .style(Role::Heading(1))
                        .add_modifier
                        .contains(Modifier::BOLD)
                );
            }
        }
    }

    #[test]
    fn every_theme_exports_a_stylesheet_that_covers_the_page() {
        for name in ThemeName::all() {
            let sheet = css(name);
            // A page has to bring its own background: there is no terminal
            // behind it to supply one.
            assert!(
                sheet.contains("body { margin: 0; background: #"),
                "{name:?}"
            );
            for selector in [
                "h1 {",
                "h6 {",
                "a {",
                "em {",
                "strong {",
                "del {",
                "code {",
                "pre {",
                "blockquote {",
                "th, td {",
                "hr {",
                "[data-math-style] {",
                "section.footnotes {",
                ".markdown-alert {",
                ".markdown-alert-caution {",
                "@media print",
            ] {
                assert!(sheet.contains(selector), "{name:?} is missing {selector}");
            }
            // Every class the highlighter can write has a rule, or a token
            // would export as a span with no styling at all.
            for (_, class) in export::TOKEN_CLASSES {
                assert!(
                    sheet.contains(&format!(".{class} {{")),
                    "{name:?} missing .{class}"
                );
            }
        }
    }

    #[test]
    fn the_exported_stylesheet_is_the_palette_it_came_from() {
        let dark = css(ThemeName::Default);
        assert!(dark.contains("color-scheme: dark"));
        // Mocha's peach heading, as hex, the same value the terminal gets.
        assert!(dark.contains("h1 { color: #fab387;"), "got {dark}");
        let light = css(ThemeName::Light);
        assert!(light.contains("color-scheme: light"));
        assert!(light.contains("h1 { color: #8839ef;"), "got {light}");
    }

    #[test]
    fn the_minimal_theme_exports_without_colour() {
        // It has none to export. What it does have is weight and style, and
        // a page needs the two colors no palette carries.
        let sheet = css(ThemeName::Minimal);
        assert!(sheet.contains("background: #ffffff"));
        // White on that page, as they were once, headings are not there.
        assert!(sheet.contains("h1 { font-weight: 700; text-decoration: underline;"));
        assert!(!sheet.contains("; color: #") && !sheet.contains("{ color: #"));
        assert!(sheet.contains(".t-k { font-weight: 700; }"), "got {sheet}");
        assert!(
            sheet.contains(".t-c { font-style: italic; }"),
            "got {sheet}"
        );
        // No token class invents a color.
        assert!(!sheet.contains(".t-s { color"), "got {sheet}");
    }

    #[test]
    fn a_callout_colours_its_bar_and_not_its_prose() {
        // The reader draws the bar in a column of its own, so the body text
        // keeps the page's color. Setting the kind's color outright would
        // tint every word in the callout.
        let sheet = css(ThemeName::Default);
        assert!(
            sheet.contains(".markdown-alert-warning { border-left-color: #f9e2af; }"),
            "got {sheet}"
        );
        assert!(
            sheet.contains(".markdown-alert-warning .markdown-alert-title { color: #f9e2af;"),
            "got {sheet}"
        );
    }

    #[test]
    fn detection_answers_without_a_terminal() {
        // There is no terminal under `cargo test`. This must not panic, and
        // must land on a real depth.
        let depth = detect_depth();
        assert!(matches!(
            depth,
            Depth::TrueColor | Depth::Ansi256 | Depth::Ansi16
        ));
    }
}

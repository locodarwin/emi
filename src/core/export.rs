//! Exporting a document: a standalone HTML file, and a PDF made from it by
//! whatever converter the machine already has.
//!
//! This is the one place emi parses a document twice. `render_out` copies the
//! reading itself, row by row, so what lands on the clipboard is what was on
//! the screen; the exporter instead hands the source back to comrak and takes
//! its HTML. The reason is what the output is for: an exported file goes to
//! someone else, and a reader of it wants `<h1>`, `<ul>` and `<a href>` -
//! headings that build an outline, lists that reflow, links that can be
//! clicked - rather than a transcript of a terminal screen. Rows of styled
//! spans would have been a screenshot in HTML's clothing.
//!
//! The cost is honest and worth naming: a quirk of the reading is not
//! necessarily a quirk of the export, and the two can drift. Both read the
//! same comrak options, every construct the reader renders has an export
//! test, and the highlighting in a code block is the same lexer the screen
//! uses, plugged into comrak's own hook.
//!
//! No new dependency: the PDF is the first converter found on `PATH`, and
//! the quality of it is the user's choice of tool rather than ours.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use comrak::adapters::SyntaxHighlighterAdapter;
use comrak::markdown_to_html_with_plugins;
use comrak::options::Plugins;

use crate::core::links::{self, Resolution};
use crate::core::md::{self, Embeds};
use crate::core::model::Role;
use crate::core::syntax;

/// The class a code token carries in the exported HTML, and with it the role
/// whose colour the stylesheet gives that class.
///
/// One table, read from both ends: the highlighter writes the class and
/// `ui::theme::css` writes the rule. Two lists would be two chances to
/// misspell a class name into silence.
pub const TOKEN_CLASSES: &[(Role, &str)] = &[
    (Role::CodeKeyword, "t-k"),
    (Role::CodeString, "t-s"),
    (Role::CodeComment, "t-c"),
    (Role::CodeNumber, "t-n"),
    (Role::CodeMeta, "t-m"),
    // A highlighted markdown block paints with markdown's own roles, so the
    // exported page needs them inside a `<pre>` too.
    (Role::Heading(1), "t-h1"),
    (Role::Heading(2), "t-h2"),
    (Role::Heading(3), "t-h3"),
    (Role::Heading(4), "t-h4"),
    (Role::Heading(5), "t-h5"),
    (Role::Heading(6), "t-h6"),
    (Role::InlineCode, "t-code"),
    (Role::Link, "t-link"),
    (Role::Strong, "t-strong"),
    (Role::Emphasis, "t-em"),
    (Role::Strikethrough, "t-del"),
    (Role::Math, "t-math"),
    (Role::BlockQuote, "t-quote"),
    (Role::ListBullet, "t-bullet"),
    (Role::ListNumber, "t-num"),
    (Role::TaskList, "t-task"),
    (Role::Table, "t-table"),
    (Role::ThematicBreak, "t-rule"),
];

/// The class for a role, or `None` for the role a code block's ordinary text
/// carries, which inherits and so needs no span at all.
fn token_class(role: Role) -> Option<&'static str> {
    TOKEN_CLASSES
        .iter()
        .find(|(known, _)| *known == role)
        .map(|(_, class)| *class)
}

/// A standalone HTML document: one file, styles included, nothing fetched.
///
/// `css` is the stylesheet body, which the caller builds from its theme -
/// `core` does not know what a colour looks like. `embeds` is the file
/// context an `![[embed]]` resolves against, and without it a directive
/// exports as the text it is.
pub fn html(source: &str, title: &str, css: &str, embeds: Option<Embeds>) -> String {
    let expanded = match &embeds {
        Some(embeds) => expand(source, embeds, &mut vec![key(&embeds.current)]),
        None => source.to_string(),
    };
    let highlighter = Highlighter;
    let mut plugins = Plugins::default();
    plugins.render.codefence_syntax_highlighter = Some(&highlighter);
    let body = markdown_to_html_with_plugins(&expanded, &md::options(), &plugins);
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{}</title>\n<style>\n{}</style>\n</head>\n<body>\n<main>\n{}</main>\n\
         </body>\n</html>\n",
        escape(title),
        css,
        body
    )
}

/// Escape the four characters that would otherwise be markup.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

/// emi's own lexer, in comrak's syntax-highlighting hook.
///
/// comrak's syntect-backed highlighter is in the default features emi does
/// not take, and taking it would mean two highlighters disagreeing about the
/// same block. This way the exported page and the screen are painted from
/// one set of tables.
struct Highlighter;

impl SyntaxHighlighterAdapter for Highlighter {
    fn write_highlighted(
        &self,
        output: &mut dyn fmt::Write,
        lang: Option<&str>,
        code: &str,
    ) -> fmt::Result {
        let Some(language) = lang.and_then(syntax::language) else {
            // A language emi does not know, or none named at all: the text
            // as it stands, escaped.
            return output.write_str(&escape(code));
        };
        let lines: Vec<String> = code.split('\n').map(str::to_string).collect();
        let painted = syntax::highlight(language, &lines);
        for (index, spans) in painted.iter().enumerate() {
            if index > 0 {
                output.write_str("\n")?;
            }
            for span in spans {
                match token_class(span.role) {
                    Some(class) => {
                        write!(
                            output,
                            "<span class=\"{class}\">{}</span>",
                            escape(&span.text)
                        )?;
                    }
                    None => output.write_str(&escape(&span.text))?,
                }
            }
        }
        Ok(())
    }

    fn write_pre_tag(
        &self,
        output: &mut dyn fmt::Write,
        _attributes: std::collections::HashMap<&'static str, std::borrow::Cow<'_, str>>,
    ) -> fmt::Result {
        output.write_str("<pre>")
    }

    fn write_code_tag(
        &self,
        output: &mut dyn fmt::Write,
        attributes: std::collections::HashMap<&'static str, std::borrow::Cow<'_, str>>,
    ) -> fmt::Result {
        // Keep comrak's `class="language-c"`, which is the convention every
        // other tool reading this file will look for.
        match attributes.get("class") {
            Some(class) => write!(output, "<code class=\"{}\">", escape(class)),
            None => output.write_str("<code>"),
        }
    }
}

// ---------------------------------------------------------------------------
// Embeds
// ---------------------------------------------------------------------------

/// Expand every `![[embed]]` directive into the text it names.
///
/// The reader transcludes an embed, so an export that showed the directive
/// instead would be a different document from the one on screen. Expanding
/// the source rather than stitching HTML keeps one parser: the embedded file
/// is markdown, and comrak reads it in context.
///
/// The expansion is seamless - no gutter, no marker. On the screen a gutter
/// says "this is from elsewhere" to someone who can go and look; in a file
/// sent to someone else there is nothing to go and look at, and the content
/// is the point.
fn expand(source: &str, embeds: &Embeds, stack: &mut Vec<PathBuf>) -> String {
    let mut out = Vec::new();
    for line in source.lines() {
        let Some(target) = md::embed_directive(line) else {
            out.push(line.to_string());
            continue;
        };
        out.push(String::new());
        out.push(expand_one(&target, embeds, stack));
        out.push(String::new());
    }
    out.join("\n")
}

/// One directive, expanded or explained.
///
/// A failure comes out as the same bracketed text the reader shows in its
/// place. Markdown leaves `[embed not found: note]` alone - a shortcut
/// reference with no definition is literal text - so the export says what
/// the screen says, and a directive that rendered as nothing would look like
/// a hole in the document.
fn expand_one(target: &str, embeds: &Embeds, stack: &mut Vec<PathBuf>) -> String {
    if stack.len() > md::MAX_EMBED_DEPTH {
        return format!("[embed too deep: {target}]");
    }
    let Resolution::Existing(path) = links::resolve(&embeds.current, &embeds.root, target) else {
        return format!("[embed not found: {target}]");
    };
    let path_key = key(&path);
    if stack.contains(&path_key) {
        return format!("[embed would repeat itself: {target}]");
    }
    let Ok(text) = std::fs::read_to_string(&path) else {
        return format!("[embed cannot be read: {target}]");
    };
    let section = target.split_once('#').map(|(_, heading)| heading.trim());
    let text = match section {
        Some(heading) => match section_of(&text, heading) {
            Some(found) => found,
            None => return format!("[embed has no heading: {target}]"),
        },
        None => text,
    };
    let inner = Embeds {
        current: path,
        root: embeds.root.clone(),
    };
    stack.push(path_key);
    let expanded = expand(&text, &inner, stack);
    stack.pop();
    expanded
}

/// The canonical path, or the path as given when it cannot be canonicalised,
/// which is what makes a cycle recognisable.
fn key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A heading and everything under it, up to the next heading at that level
/// or above.
///
/// This is the same rule `md::heading_section` applies to the parsed tree,
/// over lines instead, because what goes to comrak here is source. The
/// titles are compared with the common inline markers dropped, so
/// `## My *Heading*` answers to `My Heading` the way the tree's version
/// does. The two are worth keeping in step; a divergence would mean an
/// export quietly embedding a different section from the one on screen.
fn section_of(text: &str, wanted: &str) -> Option<String> {
    let wanted = strip_inline(wanted.trim());
    let mut taken: Vec<&str> = Vec::new();
    let mut level = 0;
    for line in text.lines() {
        match heading_of(line) {
            Some((found, title)) if taken.is_empty() => {
                if strip_inline(title).eq_ignore_ascii_case(&wanted) {
                    level = found;
                    taken.push(line);
                }
            }
            Some((found, _)) if found <= level => break,
            _ if taken.is_empty() => {}
            _ => taken.push(line),
        }
    }
    (!taken.is_empty()).then(|| taken.join("\n"))
}

/// An ATX heading's level and title, `## Title ##` included.
fn heading_of(line: &str) -> Option<(usize, &str)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    if !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    Some((hashes, rest.trim().trim_end_matches('#').trim()))
}

/// A title with the inline markers that do not change what it says removed.
fn strip_inline(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '*' | '_' | '`' | '~'))
        .collect()
}

// ---------------------------------------------------------------------------
// PDF
// ---------------------------------------------------------------------------

/// A tool that can turn an HTML file into a PDF.
pub struct Converter {
    /// The programs to try, in order. Several because a browser ships under
    /// several names and emi should not care which one a distribution chose.
    pub programs: &'static [&'static str],
    /// Its arguments, with `{html}` and `{pdf}` standing in for the paths.
    pub args: &'static [&'static str],
}

impl Converter {
    /// The name to use when talking about this converter.
    pub fn label(&self) -> &'static str {
        self.programs.first().copied().unwrap_or_default()
    }
}

/// The converters emi probes for, in the order it probes them.
///
/// Ordered by what happens to the stylesheet emi just embedded. weasyprint
/// is built for exactly this and reads the CSS as paged media. A headless
/// browser renders it faithfully too, and is on far more machines. wkhtmltopdf
/// is an older engine that handles this much CSS perfectly well. pandoc is
/// last because it is the one that throws the stylesheet away: its HTML to
/// PDF route re-typesets through LaTeX, which produces a good-looking
/// document that is not the one emi described.
///
/// typst was in the settled plan and is not here: it compiles its own
/// markup and cannot read HTML at all, so probing for it would only ever
/// have found a tool that could not do the job.
pub const CONVERTERS: &[Converter] = &[
    Converter {
        programs: &["weasyprint"],
        args: &["{html}", "{pdf}"],
    },
    Converter {
        programs: &["chromium", "chromium-browser", "google-chrome", "chrome"],
        args: &[
            "--headless",
            "--disable-gpu",
            "--no-pdf-header-footer",
            "--print-to-pdf={pdf}",
            "{html}",
        ],
    },
    Converter {
        programs: &["wkhtmltopdf"],
        args: &["--quiet", "{html}", "{pdf}"],
    },
    Converter {
        programs: &["pandoc"],
        args: &["{html}", "-o", "{pdf}"],
    },
];

/// What happened when emi tried to make a PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pdf {
    /// It was written, by this program.
    Made(String),
    /// Nothing on `PATH` could do it. [`looked_for`] says what was tried.
    NoConverter,
    /// A converter was there and did not succeed.
    Failed { program: String, detail: String },
}

/// The converters by name, for the message emi shows when none is installed.
pub fn looked_for() -> String {
    let names: Vec<&str> = CONVERTERS.iter().map(Converter::label).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// Convert `html_path` to `pdf_path`.
///
/// `command` overrides the probe entirely: the configured template's first
/// word is the program and the rest are its arguments, with `{html}` and
/// `{pdf}` substituted. It is split on whitespace and nothing else, so a
/// path with a space in it belongs in the placeholders rather than the
/// template.
///
/// Both paths should be absolute. A converter runs wherever emi was started
/// and a browser in particular reads its input as a URL.
pub fn pdf(html_path: &Path, pdf_path: &Path, command: Option<&str>) -> Pdf {
    if let Some(template) = command.map(str::trim).filter(|text| !text.is_empty()) {
        let mut words = template.split_whitespace();
        let Some(program) = words.next() else {
            return Pdf::NoConverter;
        };
        let args: Vec<String> = words.map(|arg| fill(arg, html_path, pdf_path)).collect();
        return match run(program, &args, pdf_path) {
            Run::Ok => Pdf::Made(program.to_string()),
            // A configured command that is not installed is a mistake worth
            // naming, rather than something to fall back from: the whole
            // point of setting it was to choose.
            Run::Missing => Pdf::Failed {
                program: program.to_string(),
                detail: "not found on PATH".to_string(),
            },
            Run::Failed(detail) => Pdf::Failed {
                program: program.to_string(),
                detail,
            },
        };
    }

    for converter in CONVERTERS {
        for program in converter.programs {
            let args: Vec<String> = converter
                .args
                .iter()
                .map(|arg| fill(arg, html_path, pdf_path))
                .collect();
            match run(program, &args, pdf_path) {
                Run::Missing => continue,
                Run::Ok => return Pdf::Made((*program).to_string()),
                // Installed and broken is reported, not walked past. A
                // sandbox a browser cannot start in is something to fix or
                // to override, and quietly producing a worse PDF from the
                // next tool along would hide it.
                Run::Failed(detail) => {
                    return Pdf::Failed {
                        program: (*program).to_string(),
                        detail,
                    };
                }
            }
        }
    }
    Pdf::NoConverter
}

/// `{html}` and `{pdf}` in one argument, replaced wherever they appear:
/// a browser wants `--print-to-pdf=/path`, not two words.
fn fill(arg: &str, html_path: &Path, pdf_path: &Path) -> String {
    arg.replace("{html}", &html_path.to_string_lossy())
        .replace("{pdf}", &pdf_path.to_string_lossy())
}

enum Run {
    Ok,
    Missing,
    Failed(String),
}

fn run(program: &str, args: &[String], pdf_path: &Path) -> Run {
    let output = match Command::new(program).args(args).output() {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Run::Missing,
        Err(error) => return Run::Failed(error.to_string()),
    };
    if !output.status.success() {
        return Run::Failed(first_line(&output.stderr));
    }
    // A zero exit is not a PDF. A headless browser in particular will
    // report success having written nothing at all.
    match std::fs::metadata(pdf_path) {
        Ok(meta) if meta.len() > 0 => Run::Ok,
        _ => Run::Failed("exited cleanly and wrote no file".to_string()),
    }
}

/// The first line of a converter's complaint, which is the part worth a
/// status line.
fn first_line(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("failed with no message");
    line.chars().take(120).collect()
}

#[cfg(test)]
mod tests {
    use super::{CONVERTERS, Converter, Pdf, html, looked_for, pdf, section_of};
    use crate::core::md::Embeds;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    /// Every construct emi renders, in one document.
    const EVERYTHING: &str = "\
---\ntitle: Front matter\n---\n\n\
# A heading\n\n\
A paragraph with *emphasis*, **strong**, ~~gone~~, `code`, a [link](other.md),\n\
$x+1$ and a footnote[^1].\n\n\
- a bullet\n- [ ] a task\n\n\
1. an item\n\n\
> quoted\n\n\
> [!WARNING] Mind this\n> The body.\n\n\
| a | b |\n|---|---|\n| 1 | 2 |\n\n\
```c\nint x = 1; /* a comment */\n```\n\n\
---\n\n\
$$\nx = 1\n$$\n\n\
[^1]: The note.\n";

    fn page(source: &str) -> String {
        html(source, "A title", "body { color: red; }", None)
    }

    /// A tree of files, and the embed context for the first one.
    fn tree(files: &[(&str, &str)]) -> (TempDir, Embeds) {
        let dir = TempDir::new().expect("temp dir");
        for (name, text) in files {
            std::fs::write(dir.path().join(name), text).expect("write fixture");
        }
        let embeds = Embeds {
            current: dir.path().join(files[0].0),
            root: dir.path().to_path_buf(),
        };
        (dir, embeds)
    }

    #[test]
    fn the_page_stands_on_its_own() {
        let out = page("# Hi\n");
        assert!(out.starts_with("<!DOCTYPE html>"), "got {out}");
        assert!(out.contains("<title>A title</title>"));
        assert!(out.contains("<style>\nbody { color: red; }</style>"));
        assert!(out.trim_end().ends_with("</html>"));
        // Nothing to fetch: a page that needed a second file would not
        // survive being emailed, and a converter would render it unstyled.
        assert!(!out.contains("<link"), "got {out}");
        assert!(!out.contains("src=\"http"), "got {out}");
    }

    #[test]
    fn a_title_with_markup_in_it_is_escaped() {
        let out = html("x\n", "Tom & <Jerry>", "", None);
        assert!(
            out.contains("<title>Tom &amp; &lt;Jerry&gt;</title>"),
            "got {out}"
        );
    }

    #[test]
    fn every_construct_reaches_the_html_as_itself() {
        let out = page(EVERYTHING);
        for wanted in [
            "<h1>",
            "<em>",
            "<strong>",
            "<del>",
            "<code>",
            "href=\"other.md\"",
            "data-math-style",
            "<ul>",
            "<li>",
            "type=\"checkbox\"",
            "<ol>",
            "<blockquote>",
            "markdown-alert-warning",
            "markdown-alert-title",
            "Mind this",
            "<table>",
            "<th>",
            "<pre>",
            "class=\"language-c\"",
            "<hr",
            "footnotes",
        ] {
            assert!(out.contains(wanted), "missing {wanted} in\n{out}");
        }
    }

    #[test]
    fn frontmatter_does_not_reach_the_page() {
        // It is metadata about the document, not part of it. The reader
        // shows it because the reader is showing you your own file.
        let out = page(EVERYTHING);
        assert!(!out.contains("title: Front matter"), "got {out}");
    }

    #[test]
    fn a_code_block_carries_the_readers_own_highlighting() {
        let out = page("```c\nint x = 1; /* hi */\n```\n");
        assert!(out.contains("<span class=\"t-k\">int</span>"), "got {out}");
        assert!(out.contains("<span class=\"t-n\">1</span>"), "got {out}");
        assert!(
            out.contains("<span class=\"t-c\">/* hi */</span>"),
            "got {out}"
        );
    }

    #[test]
    fn a_language_emi_does_not_know_exports_as_plain_code() {
        let out = page("```go\nfunc main() {}\n```\n");
        assert!(out.contains("func main() {}"), "got {out}");
        assert!(!out.contains("t-k"), "got {out}");
    }

    #[test]
    fn code_is_escaped_rather_than_rendered() {
        // The one place markup in the source is text by definition, in both
        // the highlighted and the unhighlighted path.
        let highlighted = page("```c\nif (a < b && c > d) {}\n```\n");
        assert!(
            highlighted.contains("a &lt; b &amp;&amp; c &gt; d"),
            "got {highlighted}"
        );
        let plain = page("```nolang\n<script>alert(1)</script>\n```\n");
        assert!(plain.contains("&lt;script&gt;"), "got {plain}");
        assert!(!plain.contains("<script>"), "got {plain}");
    }

    #[test]
    fn the_page_closes_every_tag_it_opens() {
        // The highlighter writes raw tags into comrak's output, so an
        // unclosed span there would be emi's own doing rather than the
        // parser's, and it would swallow the rest of the block.
        let out = page(EVERYTHING);
        for tag in [
            "span", "div", "p", "pre", "code", "table", "ul", "ol", "li", "main",
        ] {
            // Counted with the delimiter, or `<p` would find every `<pre`.
            let opened =
                out.matches(&format!("<{tag}>")).count() + out.matches(&format!("<{tag} ")).count();
            let closed = out.matches(&format!("</{tag}>")).count();
            assert_eq!(opened, closed, "{tag}: {opened} open, {closed} closed");
        }
        assert!(out.matches("<span").count() > 0, "nothing was highlighted");
    }

    #[test]
    fn an_embed_expands_into_the_page() {
        let (dir, embeds) = tree(&[
            ("host.md", "Before.\n\n![[note]]\n\nAfter.\n"),
            ("note.md", "## The note\n\nIts body.\n"),
        ]);
        let out = html("Before.\n\n![[note]]\n\nAfter.\n", "t", "", Some(embeds));
        drop(dir);
        // The note's own markdown, parsed in place rather than quoted.
        assert!(out.contains("<h2>The note</h2>"), "got {out}");
        assert!(out.contains("Its body."), "got {out}");
        // And no trace of the directive.
        assert!(!out.contains("[["), "got {out}");
    }

    #[test]
    fn an_embed_can_take_one_section() {
        let (dir, embeds) = tree(&[
            ("host.md", "![[note#Second]]\n"),
            (
                "note.md",
                "# Note\n\n## First\n\nOne.\n\n## Second\n\nTwo.\n\n## Third\n\nThree.\n",
            ),
        ]);
        let out = html("![[note#Second]]\n", "t", "", Some(embeds));
        drop(dir);
        assert!(out.contains("Two."), "got {out}");
        assert!(!out.contains("One."), "got {out}");
        assert!(!out.contains("Three."), "got {out}");
    }

    #[test]
    fn a_failed_embed_says_so_on_the_page() {
        // The same words the reader puts in its place. A directive that
        // exported as nothing would look like a hole in the document.
        let (dir, embeds) = tree(&[("host.md", "![[nowhere]]\n")]);
        let out = html("![[nowhere]]\n", "t", "", Some(embeds));
        drop(dir);
        assert!(out.contains("[embed not found: nowhere]"), "got {out}");
    }

    #[test]
    fn an_embed_loop_is_reported_rather_than_followed() {
        let (dir, embeds) = tree(&[
            ("host.md", "![[other]]\n"),
            ("other.md", "Other.\n\n![[host]]\n"),
        ]);
        let out = html("![[other]]\n", "t", "", Some(embeds));
        drop(dir);
        assert!(out.contains("Other."), "got {out}");
        assert!(out.contains("embed would repeat itself"), "got {out}");
    }

    #[test]
    fn an_embed_with_no_file_context_exports_as_written() {
        // The directive is all emi has: there is no directory to resolve
        // against, which is the case for a document that came from a string.
        let out = page("![[note]]\n");
        assert!(out.contains("note"), "got {out}");
    }

    #[test]
    fn a_section_runs_to_the_next_heading_at_its_level_or_above() {
        let text = "# Top\n\n## Wanted\n\nBody.\n\n### Under it\n\nAlso.\n\n## Next\n\nNo.\n";
        let section = section_of(text, "Wanted").expect("found");
        assert!(section.contains("Body."));
        assert!(section.contains("Also."), "a deeper heading is part of it");
        assert!(!section.contains("No."));
        assert!(section.starts_with("## Wanted"));
    }

    #[test]
    fn a_section_title_matches_with_its_markup_dropped() {
        // `md::heading_section` compares the heading's text, which the parser
        // has already stripped of markup. The line-based version has to drop
        // it itself or the two would disagree about the same document.
        let text = "## My *Heading*\n\nBody.\n";
        assert!(section_of(text, "My Heading").is_some());
        assert!(section_of(text, "my heading").is_some(), "case folds");
        assert!(section_of(text, "Nothing").is_none());
    }

    #[test]
    fn the_converter_list_reads_as_a_sentence() {
        let names = looked_for();
        assert!(names.starts_with("weasyprint, "), "got {names}");
        assert!(names.contains(" or pandoc"), "got {names}");
    }

    #[test]
    fn every_converter_names_both_paths() {
        // A template missing `{pdf}` would run and write nothing, which the
        // caller would then report as a converter that exited cleanly.
        for converter in CONVERTERS {
            let args = converter.args.join(" ");
            assert!(args.contains("{html}"), "{}", converter.label());
            assert!(args.contains("{pdf}"), "{}", converter.label());
            assert!(!converter.programs.is_empty());
        }
    }

    fn paths(dir: &TempDir) -> (PathBuf, PathBuf) {
        let html_path = dir.path().join("in.html");
        std::fs::write(&html_path, "<html></html>").expect("write html");
        (html_path, dir.path().join("out.pdf"))
    }

    #[test]
    fn a_configured_command_runs_with_the_paths_filled_in() {
        // `cp` stands in for a converter: it is on every machine, it takes
        // the two paths in the same order, and it writes a non-empty file.
        let dir = TempDir::new().expect("temp dir");
        let (html_path, pdf_path) = paths(&dir);
        let made = pdf(&html_path, &pdf_path, Some("cp {html} {pdf}"));
        assert_eq!(made, Pdf::Made("cp".to_string()));
        assert!(pdf_path.exists());
    }

    #[test]
    fn a_configured_command_that_is_not_installed_is_reported_rather_than_replaced() {
        // Setting it was the act of choosing. Falling back to the probe
        // would quietly use the tool the setting rejected.
        let dir = TempDir::new().expect("temp dir");
        let (html_path, pdf_path) = paths(&dir);
        let outcome = pdf(
            &html_path,
            &pdf_path,
            Some("emi-no-such-converter {html} {pdf}"),
        );
        assert_eq!(
            outcome,
            Pdf::Failed {
                program: "emi-no-such-converter".to_string(),
                detail: "not found on PATH".to_string(),
            }
        );
    }

    #[test]
    fn a_converter_that_exits_cleanly_and_writes_nothing_has_not_made_a_pdf() {
        let dir = TempDir::new().expect("temp dir");
        let (html_path, pdf_path) = paths(&dir);
        // `true` succeeds and writes no file at all.
        let outcome = pdf(&html_path, &pdf_path, Some("true {html} {pdf}"));
        assert!(
            matches!(&outcome, Pdf::Failed { detail, .. } if detail.contains("wrote no file")),
            "got {outcome:?}"
        );
        // And an empty file is no better: a headless browser that fails
        // late leaves exactly this behind.
        std::fs::write(&pdf_path, "").expect("write empty");
        let outcome = pdf(&html_path, &pdf_path, Some("true {html} {pdf}"));
        assert!(
            matches!(&outcome, Pdf::Failed { detail, .. } if detail.contains("wrote no file")),
            "got {outcome:?}"
        );
    }

    #[test]
    fn a_converter_that_fails_is_reported_with_what_it_said() {
        let dir = TempDir::new().expect("temp dir");
        let (html_path, pdf_path) = paths(&dir);
        let outcome = pdf(&html_path, &pdf_path, Some("false"));
        assert!(
            matches!(&outcome, Pdf::Failed { program, .. } if program == "false"),
            "got {outcome:?}"
        );
    }

    #[test]
    fn an_empty_configured_command_falls_back_to_the_probe() {
        // A setting left as `pdf_command = ""` is a half-finished edit, not
        // an instruction to run nothing at all.
        let dir = TempDir::new().expect("temp dir");
        let (html_path, pdf_path) = paths(&dir);
        let outcome = pdf(&html_path, &pdf_path, Some("   "));
        // What the probe finds depends on the machine, so the only thing
        // under test is that it probed rather than failing on an empty
        // program name.
        assert!(
            !matches!(&outcome, Pdf::Failed { program, .. } if program.is_empty()),
            "got {outcome:?}"
        );
    }

    #[test]
    fn a_label_is_the_first_program_it_would_try() {
        let converter = Converter {
            programs: &["chromium", "chromium-browser"],
            args: &["{html}", "{pdf}"],
        };
        assert_eq!(converter.label(), "chromium");
        assert_eq!(Path::new("/x/y.html").extension().unwrap(), "html");
    }
}

//! Syntax highlighting for fenced code blocks.
//!
//! Table-driven: a language is a table of keywords, comment and string
//! rules, and one scanner reads every one of them. The alternative was a
//! grammar crate per language, which the v1 set rules out on its own - no
//! crate supplies an AutoIt grammar - and which would have made emi's
//! rendering depend on six parsers it does not control.
//!
//! The scanner is deliberately a lexer and not a parser. It knows what a
//! string, a comment, a number, a keyword and a directive look like, and it
//! knows nothing about scope, types or declarations. That is the whole of
//! what color can usefully say in a terminal, and it is what survives
//! looking at a fragment: a code block is nearly always a fragment, and a
//! parser handed half a function has to guess anyway.
//!
//! Everything the scanner does not recognize - identifiers, operators,
//! punctuation, whitespace - keeps [`Role::CodeBlock`], which is what an
//! unhighlighted block is painted with from end to end. So a block that
//! fails to highlight degrades to the old look rather than to nonsense.
//!
//! Markdown is the exception, and has its own line lexer. It paints markdown
//! source with markdown's own roles - a heading reads as a heading, a bullet
//! as a bullet - under one rule: an inline construct paints whole,
//! delimiters included, and so does a heading line, while a block gutter (a
//! bullet, a number, a quote bar, a task box) paints only its marker and
//! leaves its text to be lexed. Its body text stays `CodeBlock`, because the
//! fence lines are not in the literal and prose painted as prose would make
//! a markdown sample indistinguishable from the document holding it.

use crate::core::model::{Role, Span, push_span};

/// A language the fence's info string can name.
pub struct Language {
    /// The canonical name, lowercase.
    pub name: &'static str,
    /// Other spellings of it, lowercase. A leading `.` is stripped before
    /// matching, so `.au3` names AutoIt the way the file does.
    aliases: &'static [&'static str],
    rules: Rules,
}

/// How a language is lexed.
enum Rules {
    /// By the generic scanner, from these tables.
    Tokens(Tokens),
    /// By markdown's own line lexer.
    Markdown,
}

/// How a string or character literal opens, closes and escapes.
struct StringRule {
    /// Text that must sit immediately before the opening delimiter and
    /// belongs to the literal: `@` or `$` on a C# string, `r`/`f`/`rb` on a
    /// Python one. Matched without regard to case, and the longest one wins,
    /// so `rb"` is not read as `r` followed by a bare `b"`. A rule that
    /// lists prefixes matches only with one of them, because a prefix
    /// usually changes the escaping: a C# `@"..."` takes no backslash
    /// escapes where a bare `"..."` does, and one rule covering both would
    /// have to pick the wrong answer for one of them.
    prefixes: &'static [&'static str],
    open: &'static str,
    close: &'static str,
    /// A backslash escapes the next character, so `"\""` is one literal.
    escape: bool,
    /// The closing delimiter doubled stands for itself, which is how AutoIt
    /// and a C# verbatim string quote a quote.
    doubled: bool,
    /// May the literal cross a line end?
    multiline: bool,
}

/// A string rule with nothing turned on, for `..` to fill the rest.
const STRING: StringRule = StringRule {
    prefixes: &[],
    open: "\"",
    close: "\"",
    escape: false,
    doubled: false,
    multiline: false,
};

/// The generic scanner's tables for one language.
struct Tokens {
    /// Looked up in order; several sets so a dialect can name its parent's
    /// list instead of copying it.
    keyword_sets: &'static [&'static [&'static str]],
    /// Keywords match without regard to case, which is AutoIt's rule.
    fold_case: bool,
    line_comments: &'static [&'static str],
    /// Open and close, tried longest-first by the order written.
    block_comments: &'static [(&'static str, &'static str)],
    /// Tried in order, so a triple quote has to come before a single one.
    strings: &'static [StringRule],
    /// Characters that may begin an identifier besides a letter or `_`.
    ident_starts: &'static [char],
    /// An identifier beginning with one of these names something the
    /// toolchain provides rather than the program: AutoIt's `@ScriptDir`.
    meta_starts: &'static [char],
    /// At the head of a line, one of these followed by a word is a
    /// directive: `#` for the C preprocessor and AutoIt, `@` for a Python
    /// decorator. Any word at all, rather than a list per dialect: the
    /// sigil is the part that means "this line is not program text", and a
    /// whitelist would only turn an unknown directive into stray operators.
    directive_sigils: &'static [char],
    /// After an `include`-like directive, `<name>` on the same line is a
    /// header name rather than two comparisons.
    angle_headers: bool,
    /// Raw strings, which differ enough between languages to be named
    /// rather than flagged.
    raw_strings: Raw,
    /// A `'...'` holding exactly one character or one escape is a character
    /// literal, and a `'` that is not that is not a literal at all. This is
    /// Rust, where `'a` is a lifetime: treating it as an unterminated
    /// literal would paint the rest of the line as a string, which is the
    /// failure this whole module is meant to avoid.
    char_literal: bool,
    /// A line comment only starts a comment at the beginning of a word,
    /// which is the shell's rule and the reason `${#var}` is not a comment.
    comment_needs_word_start: bool,
    /// At the head of a line, a word followed by `:` is a key rather than an
    /// identifier. YAML is nothing but these, and without it a YAML block
    /// highlights its strings and nothing else.
    key_before_colon: bool,
}

/// The raw-string forms the scanner knows.
#[derive(PartialEq, Eq)]
enum Raw {
    None,
    /// `R"delim(...)delim"`, closing on the delimiter the source chose.
    Cpp,
    /// `r#"..."#`, closing on a quote and the same number of hashes.
    Rust,
}

/// Tables with nothing turned on, for `..` to fill the rest.
const TOKENS: Tokens = Tokens {
    keyword_sets: &[],
    fold_case: false,
    line_comments: &[],
    block_comments: &[],
    strings: &[],
    ident_starts: &[],
    meta_starts: &[],
    directive_sigils: &[],
    angle_headers: false,
    raw_strings: Raw::None,
    char_literal: false,
    comment_needs_word_start: false,
    key_before_colon: false,
};

/// Find the language a fence's info string names, if it is one emi knows.
///
/// The first word is what counts: `c`, but also `c++ {.numberLines}` and
/// `python,ignore`, which is how the common info-string conventions spell
/// extra attributes.
pub fn language(info: &str) -> Option<&'static Language> {
    let first = info
        .split(|c: char| c.is_whitespace() || c == ',' || c == '{' || c == ';' || c == ':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let wanted = first.strip_prefix('.').unwrap_or(&first);
    if wanted.is_empty() {
        return None;
    }
    LANGUAGES
        .iter()
        .find(|lang| lang.name == wanted || lang.aliases.contains(&wanted))
}

/// Highlight a code block's lines, one span list per line.
///
/// The lines go in already split so that this and the unhighlighted path
/// cannot disagree about where the block's rows are, and every line's spans
/// concatenate back to exactly that line: a code row is panned rather than
/// wrapped, and a row whose spans do not add up to its text would pan to the
/// wrong column.
pub fn highlight(lang: &Language, lines: &[String]) -> Vec<Vec<Span>> {
    let mut painted = lex_all(lang, lines);
    for spans in &mut painted {
        if spans.is_empty() {
            // A blank line is still a row. Pushing a span drops empty text,
            // so a blank line lexes to nothing at all, and a row holding no
            // spans is a row the layout is free to drop: the unhighlighted
            // path pushes one empty span for exactly this reason.
            spans.push(Span::new(Role::CodeBlock, String::new()));
        }
    }
    painted
}

fn lex_all(lang: &Language, lines: &[String]) -> Vec<Vec<Span>> {
    match &lang.rules {
        Rules::Tokens(tokens) => {
            let mut state = State::Code;
            lines
                .iter()
                .map(|line| lex_code(tokens, line, &mut state))
                .collect()
        }
        Rules::Markdown => {
            let mut fence = None;
            lines
                .iter()
                .map(|line| lex_markdown(line, &mut fence))
                .collect()
        }
    }
}

/// What a line left open for the next one.
#[derive(Clone)]
enum State {
    Code,
    /// Inside a block comment, waiting for `close`.
    Comment {
        close: &'static str,
    },
    /// Inside a string that crossed a line end. The close is owned because a
    /// C++ raw string's delimiter is in the source, not in the table.
    Str {
        close: String,
        escape: bool,
        doubled: bool,
    },
}

fn lex_code(t: &Tokens, line: &str, state: &mut State) -> Vec<Span> {
    let mut out = Vec::new();
    let mut i = 0;

    // Close out whatever the previous line left open.
    match std::mem::replace(state, State::Code) {
        State::Code => {}
        State::Comment { close } => match find_at(line, 0, close) {
            Some(end) => {
                i = end + close.len();
                push_span(&mut out, Role::CodeComment, &line[..i]);
            }
            None => {
                push_span(&mut out, Role::CodeComment, line);
                *state = State::Comment { close };
                return out;
            }
        },
        State::Str {
            close,
            escape,
            doubled,
        } => match scan_string(line, 0, &close, escape, doubled) {
            Some(end) => {
                i = end;
                push_span(&mut out, Role::CodeString, &line[..i]);
            }
            None => {
                push_span(&mut out, Role::CodeString, line);
                *state = State::Str {
                    close,
                    escape,
                    doubled,
                };
                return out;
            }
        },
    }

    // Only whitespace seen so far, so a directive sigil still counts as one.
    // A line that carried a comment or a string over is past its head.
    let mut head = i == 0;

    while i < line.len() {
        let rest = &line[i..];
        let ch = rest.chars().next().unwrap_or(' ');

        if ch.is_whitespace() {
            let width = rest
                .find(|c: char| !c.is_whitespace())
                .unwrap_or(rest.len());
            push_span(&mut out, Role::CodeBlock, &rest[..width]);
            i += width;
            continue;
        }

        // `word_start` is true at the head of a line and after whitespace.
        // In the shell a `#` only opens a comment there, which is what keeps
        // `${#var}` and `http://x#y` from swallowing the rest of the line.
        let word_start = i == 0 || line[..i].ends_with(char::is_whitespace);
        if (word_start || !t.comment_needs_word_start)
            && t.line_comments.iter().any(|open| rest.starts_with(open))
        {
            push_span(&mut out, Role::CodeComment, rest);
            return out;
        }

        if let Some((open, close)) = t
            .block_comments
            .iter()
            .find(|(open, _)| rest.starts_with(*open))
        {
            match find_at(line, i + open.len(), close) {
                Some(end) => {
                    let stop = end + close.len();
                    push_span(&mut out, Role::CodeComment, &line[i..stop]);
                    i = stop;
                }
                None => {
                    push_span(&mut out, Role::CodeComment, rest);
                    *state = State::Comment { close };
                    return out;
                }
            }
            head = false;
            continue;
        }

        if let Some((open_len, close)) = raw_string_open(&t.raw_strings, rest) {
            match scan_string(line, i + open_len, &close, false, false) {
                Some(end) => {
                    push_span(&mut out, Role::CodeString, &line[i..end]);
                    i = end;
                }
                None => {
                    push_span(&mut out, Role::CodeString, rest);
                    *state = State::Str {
                        close,
                        escape: false,
                        doubled: false,
                    };
                    return out;
                }
            }
            head = false;
            continue;
        }

        if t.char_literal
            && let Some(width) = char_literal(rest)
        {
            push_span(&mut out, Role::CodeString, &rest[..width]);
            i += width;
            head = false;
            continue;
        }

        if let Some((rule, open_len)) = t
            .strings
            .iter()
            .find_map(|rule| string_open(rule, rest).map(|len| (rule, len)))
        {
            match scan_string(line, i + open_len, rule.close, rule.escape, rule.doubled) {
                Some(end) => {
                    push_span(&mut out, Role::CodeString, &line[i..end]);
                    i = end;
                }
                None => {
                    push_span(&mut out, Role::CodeString, rest);
                    if rule.multiline {
                        *state = State::Str {
                            close: rule.close.to_string(),
                            escape: rule.escape,
                            doubled: rule.doubled,
                        };
                    }
                    // A single-line literal left open is a broken literal.
                    // What is there paints as a string and the next line
                    // starts clean, so one stray quote does not recolour
                    // the rest of the block.
                    return out;
                }
            }
            head = false;
            continue;
        }

        if t.key_before_colon && head {
            // A list marker is structure, not text, and what follows it is
            // still the head of its line: `- name: value` holds a key.
            if let Some(dash) = rest.strip_prefix("- ") {
                let _ = dash;
                push_span(&mut out, Role::CodeMeta, &rest[..2]);
                i += 2;
                continue;
            }
            if let Some(width) = key_word(rest) {
                push_span(&mut out, Role::CodeMeta, &rest[..width]);
                i += width;
                head = false;
                continue;
            }
        }

        if head
            && t.directive_sigils.contains(&ch)
            && let Some(word) = directive_word(rest)
        {
            push_span(&mut out, Role::CodeMeta, &rest[..word]);
            i += word;
            // `#include <stdio.h>`: the header name is one thing with a
            // name of its own, and lexing it as two comparisons around an
            // identifier is the one place this scanner would read a
            // directive line as program text.
            if t.angle_headers && include_like(&rest[..word]) {
                let after = &line[i..];
                let open = after.find(|c: char| !c.is_whitespace()).unwrap_or(0);
                if after[open..].starts_with('<')
                    && let Some(close) = after[open..].find('>')
                {
                    push_span(&mut out, Role::CodeBlock, &after[..open]);
                    let stop = open + close + 1;
                    push_span(&mut out, Role::CodeString, &after[open..stop]);
                    i += stop;
                }
            }
            head = false;
            continue;
        }

        if let Some(width) = scan_number(rest) {
            push_span(&mut out, Role::CodeNumber, &rest[..width]);
            i += width;
            head = false;
            continue;
        }

        if let Some(width) = scan_ident(t, rest) {
            let word = &rest[..width];
            let role = if word.starts_with(|c: char| t.meta_starts.contains(&c)) {
                Role::CodeMeta
            } else if is_keyword(t, word) {
                Role::CodeKeyword
            } else {
                Role::CodeBlock
            };
            push_span(&mut out, role, word);
            i += width;
            head = false;
            continue;
        }

        // An operator, a bracket, punctuation: nothing color can say about
        // it that the glyph does not already.
        let width = ch.len_utf8();
        push_span(&mut out, Role::CodeBlock, &rest[..width]);
        i += width;
        head = false;
    }

    out
}

fn find_at(line: &str, from: usize, needle: &str) -> Option<usize> {
    line.get(from..)
        .and_then(|tail| tail.find(needle))
        .map(|at| from + at)
}

/// The index one past a literal's closing delimiter, or `None` if the line
/// ends first.
fn scan_string(line: &str, from: usize, close: &str, escape: bool, doubled: bool) -> Option<usize> {
    let mut i = from;
    while i < line.len() {
        let rest = &line[i..];
        if escape && rest.starts_with('\\') {
            i = (i + 1 + step(&rest[1..])).min(line.len());
            continue;
        }
        if rest.starts_with(close) {
            let after = i + close.len();
            if doubled && line[after..].starts_with(close) {
                i = after + close.len();
                continue;
            }
            return Some(after);
        }
        i += step(rest);
    }
    None
}

/// The byte width of the first character, or one for an empty string so a
/// scan always advances.
fn step(s: &str) -> usize {
    s.chars().next().map_or(1, char::len_utf8)
}

/// The length of a string rule's prefix and opening delimiter together, if
/// the text starts with them.
fn string_open(rule: &StringRule, rest: &str) -> Option<usize> {
    if rule.prefixes.is_empty() {
        return rest.starts_with(rule.open).then_some(rule.open.len());
    }
    let mut best = None;
    for prefix in rule.prefixes {
        let matched = rest
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix));
        if matched && rest[prefix.len()..].starts_with(rule.open) {
            let len = prefix.len() + rule.open.len();
            if best.is_none_or(|seen| len > seen) {
                best = Some(len);
            }
        }
    }
    best
}

/// A raw string's opening length and the closing sequence the source chose.
///
/// Both forms exist to hold a quote, and both let the source pick a closer
/// no sane content will contain: `R"xyz(` closes on `)xyz"` and nothing
/// else, `r##"` on `"##`.
fn raw_string_open(kind: &Raw, rest: &str) -> Option<(usize, String)> {
    match kind {
        Raw::None => None,
        Raw::Cpp => cpp_raw_string(rest),
        Raw::Rust => rust_raw_string(rest),
    }
}

/// `r"..."`, `r#"..."#`, `br##"..."##`.
fn rust_raw_string(rest: &str) -> Option<(usize, String)> {
    let body = rest
        .strip_prefix("br")
        .or_else(|| rest.strip_prefix("rb"))
        .or_else(|| rest.strip_prefix('r'))?;
    let hashes = body.chars().take_while(|c| *c == '#').count();
    if !body[hashes..].starts_with('"') {
        return None;
    }
    let open = rest.len() - body.len() + hashes + 1;
    Some((open, format!("\"{}", "#".repeat(hashes))))
}

fn cpp_raw_string(rest: &str) -> Option<(usize, String)> {
    let mut at = 0;
    for prefix in ["u8", "L", "u", "U"] {
        if rest.starts_with(prefix) {
            at = prefix.len();
            break;
        }
    }
    if !rest[at..].starts_with("R\"") {
        return None;
    }
    at += 2;
    let end = find_at(rest, at, "(")?;
    let delim = &rest[at..end];
    // The standard caps the delimiter at sixteen characters and excludes
    // whitespace and parentheses from it. A `R"` that is not one of these is
    // an ordinary string after an identifier.
    if delim.len() > 16
        || delim.contains(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == '\\')
    {
        return None;
    }
    Some((end + 1, format!("){delim}\"")))
}

/// The length of a directive's sigil and what follows it: `#include`,
/// `@functools.cache`, a Rust attribute `#[derive(Debug)]` or `#![allow(x)]`,
/// a TOML table header `[server.http]`.
///
/// A bracketed body runs to its matching `]` rather than to the first
/// non-word character, because all of an attribute is the toolchain's and
/// painting `#[derive` and leaving `(Debug)]` as operators says the opposite.
fn directive_word(rest: &str) -> Option<usize> {
    let sigil = step(rest);
    // `#![allow(..)]` is the same thing as `#[derive(..)]` one level up.
    let body = sigil + usize::from(rest[sigil..].starts_with('!'));
    if rest[body..].starts_with('[') || rest.starts_with('[') {
        let from = if rest.starts_with('[') { 0 } else { body };
        return bracket_group(&rest[from..]).map(|len| from + len);
    }
    let word = rest[sigil..]
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'))
        .unwrap_or(rest.len() - sigil);
    (word > 0).then_some(sigil + word)
}

/// The length of a `[...]` group, counting nesting, or `None` if it does not
/// close on this line.
fn bracket_group(rest: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, ch) in rest.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The length of a `'x'` or `'\n'` character literal, and nothing else.
///
/// Rust's lifetimes share the quote: `&'a str` is not a literal and must not
/// start one, or the rest of the line paints as a string. A literal holds one
/// character, or a backslash and an escape, and closes immediately after it.
fn char_literal(rest: &str) -> Option<usize> {
    let body = rest.strip_prefix('\'')?;
    if let Some(escape) = body.strip_prefix('\\') {
        // `'\n'`, `'\''`, `'\u{1F600}'`. The first character after the
        // backslash is part of the escape whatever it is, so the search for
        // the closing quote starts past it: in `'\''` the quote in the
        // middle is the escaped one.
        let first = escape.chars().next()?;
        let end = escape[first.len_utf8()..].find('\'')?;
        // A quote that far away is not this literal's, it is the next one's.
        return (end <= 10).then_some(2 + first.len_utf8() + end + 1);
    }
    let ch = body.chars().next()?;
    body[ch.len_utf8()..]
        .starts_with('\'')
        .then_some(1 + ch.len_utf8() + 1)
}

/// The length of a key and its colon at the head of a line, as in YAML's
/// `name: value`. The colon has to be followed by space or end of line, or
/// `http://x` would be a key.
fn key_word(rest: &str) -> Option<usize> {
    let word = rest
        .find(|c: char| !(c.is_alphanumeric() || "_-./".contains(c)))
        .unwrap_or(rest.len());
    if word == 0 || !rest[word..].starts_with(':') {
        return None;
    }
    let after = &rest[word + 1..];
    (after.is_empty() || after.starts_with(char::is_whitespace)).then_some(word)
}

fn include_like(directive: &str) -> bool {
    let name = directive.trim_start_matches(|c: char| !c.is_alphanumeric());
    let name = name.split(['-', '_']).next().unwrap_or_default();
    name.eq_ignore_ascii_case("include") || name.eq_ignore_ascii_case("import")
}

/// The length of a numeric literal at the head of the text.
///
/// Suffixes are a fixed set rather than "letters that follow", because
/// `1if` and `1and` are legal Python and eating the keyword would hide a
/// line's whole meaning.
fn scan_number(rest: &str) -> Option<usize> {
    let mut chars = rest.char_indices().peekable();
    let (_, first) = *chars.peek()?;
    if !(first.is_ascii_digit()
        || (first == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit())))
    {
        return None;
    }

    // Characters, not bytes: `0–1` in a comment is a zero followed by a
    // three-byte dash, and slicing the second byte of it is a panic.
    let mut radix = rest.chars();
    let radix_prefixed = first == '0'
        && radix
            .nth(1)
            .is_some_and(|c| matches!(c, 'x' | 'X' | 'b' | 'B' | 'o' | 'O'))
        && radix.next().is_some();
    let mut i = if radix_prefixed { 2 } else { 0 };
    let mut seen_dot = false;
    while i < rest.len() {
        let ch = rest[i..].chars().next().unwrap_or(' ');
        let digit = if radix_prefixed {
            ch.is_ascii_hexdigit()
        } else {
            ch.is_ascii_digit()
        };
        if digit {
            i += 1;
            continue;
        }
        // A separator only separates: `1_000` and C++'s `1'000` are numbers,
        // a trailing `1_` is a number and then an identifier.
        if (ch == '_' || ch == '\'') && rest[i + 1..].starts_with(|c: char| c.is_ascii_digit()) {
            i += 1;
            continue;
        }
        if !radix_prefixed
            && ch == '.'
            && !seen_dot
            && (i > 0 || first == '.')
            && !rest[i + 1..].starts_with('.')
        {
            seen_dot = true;
            i += 1;
            continue;
        }
        if !radix_prefixed
            && matches!(ch, 'e' | 'E')
            && rest[i + 1..].starts_with(|c: char| c.is_ascii_digit() || c == '+' || c == '-')
        {
            i += 2;
            continue;
        }
        if matches!(ch, 'p' | 'P') && radix_prefixed {
            break;
        }
        break;
    }
    // `1ULL`, `1.0f`, `2.5m`, `3j`, `0x1Fu`. A radix literal reaches here
    // having already eaten every digit, so a letter that is both a digit and
    // a suffix is never read as the suffix.
    const SUFFIX: [char; 12] = ['u', 'U', 'l', 'L', 'f', 'F', 'd', 'D', 'm', 'M', 'j', 'J'];
    while rest[i..].starts_with(SUFFIX) {
        i += 1;
    }
    Some(i)
}

/// The length of an identifier at the head of the text.
fn scan_ident(t: &Tokens, rest: &str) -> Option<usize> {
    let first = rest.chars().next()?;
    if !(first.is_alphabetic() || first == '_' || t.ident_starts.contains(&first)) {
        return None;
    }
    let width = rest[first.len_utf8()..]
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len() - first.len_utf8());
    Some(first.len_utf8() + width)
}

fn is_keyword(t: &Tokens, word: &str) -> bool {
    t.keyword_sets.iter().any(|set| {
        if t.fold_case {
            set.iter().any(|known| known.eq_ignore_ascii_case(word))
        } else {
            set.contains(&word)
        }
    })
}

/// One line of markdown source.
///
/// `fence` carries the opening run of a fenced block across lines, so a
/// fence inside a markdown fence does not take the rest of the outer block
/// with it.
fn lex_markdown(line: &str, fence: &mut Option<String>) -> Vec<Span> {
    let mut out = Vec::new();
    let body = line.trim_start();
    let indent = line.len() - body.len();

    if let Some(open) = fence.take() {
        if body.starts_with(&open) && body[open.len()..].trim().is_empty() {
            push_span(&mut out, Role::CodeMeta, line);
        } else {
            *fence = Some(open);
            push_span(&mut out, Role::CodeBlock, line);
        }
        return out;
    }

    if let Some(marker) = fence_open(body) {
        *fence = Some(marker);
        push_span(&mut out, Role::CodeMeta, line);
        return out;
    }

    if thematic_break(body) {
        push_span(&mut out, Role::ThematicBreak, line);
        return out;
    }

    if let Some(level) = heading_level(body) {
        push_span(&mut out, Role::Heading(level), line);
        return out;
    }

    push_span(&mut out, Role::CodeBlock, &line[..indent]);
    let mut rest = body;

    // Quote bars stack, and each one is a gutter rather than part of the
    // text, so `> > quoted` keeps both.
    while let Some(after) = rest.strip_prefix('>') {
        let space = usize::from(after.starts_with(' '));
        push_span(&mut out, Role::BlockQuote, &rest[..1 + space]);
        rest = &after[space..];
    }

    if let Some(width) = bullet_marker(rest) {
        push_span(&mut out, Role::ListBullet, &rest[..width]);
        rest = &rest[width..];
        if let Some(box_width) = task_box(rest) {
            push_span(&mut out, Role::TaskList, &rest[..box_width]);
            rest = &rest[box_width..];
        }
    } else if let Some(width) = number_marker(rest) {
        push_span(&mut out, Role::ListNumber, &rest[..width]);
        rest = &rest[width..];
    } else if rest.starts_with('|') {
        if table_rule(rest) {
            push_span(&mut out, Role::Table, rest);
            return out;
        }
        // The pipes are the table; what sits between them is ordinary
        // markdown and is lexed as such.
        let mut i = 0;
        while i < rest.len() {
            let cell = find_at(rest, i + 1, "|").unwrap_or(rest.len());
            push_span(&mut out, Role::Table, &rest[i..i + 1]);
            inline_markdown(&rest[i + 1..cell], &mut out);
            i = cell;
        }
        return out;
    }

    inline_markdown(rest, &mut out);
    out
}

/// The opening run of a fenced block: three or more backticks or tildes.
fn fence_open(body: &str) -> Option<String> {
    let marker = body.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let run = body.chars().take_while(|c| *c == marker).count();
    (run >= 3).then(|| marker.to_string().repeat(run))
}

fn thematic_break(body: &str) -> bool {
    let marker = body.chars().next().filter(|c| "-*_".contains(*c));
    let Some(marker) = marker else {
        return false;
    };
    let marks = body.chars().filter(|c| *c == marker).count();
    marks >= 3 && body.chars().all(|c| c == marker || c == ' ')
}

fn heading_level(body: &str) -> Option<u8> {
    let hashes = body.chars().take_while(|c| *c == '#').count();
    let followed = body[hashes..].is_empty() || body[hashes..].starts_with(' ');
    ((1..=6).contains(&hashes) && followed).then_some(hashes as u8)
}

/// The width of a bullet marker and the space after it.
fn bullet_marker(rest: &str) -> Option<usize> {
    (rest.starts_with(['-', '*', '+']) && rest[1..].starts_with(' ')).then_some(2)
}

/// The width of an ordered marker and the space after it: `12.` or `3)`.
fn number_marker(rest: &str) -> Option<usize> {
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let punctuated = rest[digits..].starts_with(['.', ')']);
    let spaced = rest
        .get(digits + 1..)
        .is_some_and(|tail| tail.starts_with(' '));
    (punctuated && spaced).then_some(digits + 2)
}

/// The width of a task box, `[ ]` or `[x]`.
fn task_box(rest: &str) -> Option<usize> {
    let box_text = rest.get(..3)?;
    matches!(box_text, "[ ]" | "[x]" | "[X]").then_some(3)
}

/// A table's delimiter row, `|---|:--:|`, which carries no text at all.
fn table_rule(rest: &str) -> bool {
    rest.chars().all(|c| "|-: ".contains(c)) && rest.contains('-')
}

/// Markdown's inline constructs. Each paints whole, delimiters included: a
/// link is one thing a reader looks at, and painting its brackets apart from
/// its text would make six spans of one.
fn inline_markdown(text: &str, out: &mut Vec<Span>) {
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        // `a_b_c` is one word and `a*b*c` is emphasis, which is markdown's
        // own asymmetry: an underscore inside a word is a snake_case name.
        let intraword = text[..i].ends_with(char::is_alphanumeric);
        let found = code_span(rest)
            .map(|len| (Role::InlineCode, len))
            .or_else(|| wiki_link(rest).map(|len| (Role::Link, len)))
            .or_else(|| inline_link(rest).map(|len| (Role::Link, len)))
            .or_else(|| auto_link(rest).map(|len| (Role::Link, len)))
            .or_else(|| {
                PAIRED.iter().find_map(|(delim, role, in_word)| {
                    if !in_word && intraword {
                        return None;
                    }
                    paired(rest, delim).map(|len| (*role, len))
                })
            });
        match found {
            Some((role, len)) => {
                push_span(out, role, &rest[..len]);
                i += len;
            }
            None => {
                let width = step(rest);
                push_span(out, Role::CodeBlock, &rest[..width]);
                i += width;
            }
        }
    }
}

/// A code span, `` `x` `` or ``` ``x`` ```: n backticks close on n backticks.
fn code_span(rest: &str) -> Option<usize> {
    let run = rest.chars().take_while(|c| *c == '`').count();
    if run == 0 {
        return None;
    }
    let delim = "`".repeat(run);
    find_at(rest, run, &delim).map(|end| end + run)
}

/// `[[note]]` or `![[note]]`, which emi reads as a link and an embed.
fn wiki_link(rest: &str) -> Option<usize> {
    let open = ["![[", "[["].into_iter().find(|o| rest.starts_with(o))?;
    find_at(rest, open.len(), "]]").map(|end| end + 2)
}

/// `[text](target)`, `![alt](target)`, or a reference link's `[text]` alone.
fn inline_link(rest: &str) -> Option<usize> {
    let open = ["![", "["].into_iter().find(|o| rest.starts_with(o))?;
    let text_end = find_at(rest, open.len(), "]")? + 1;
    match rest[text_end..].starts_with('(') {
        true => find_at(rest, text_end, ")").map(|end| end + 1),
        false => Some(text_end),
    }
}

/// `<https://example.com>`, which is a link, as against `<div>`, which is
/// not.
fn auto_link(rest: &str) -> Option<usize> {
    if !rest.starts_with('<') {
        return None;
    }
    let end = find_at(rest, 1, ">")?;
    let inner = &rest[1..end];
    let linky = inner.contains("://") || inner.contains('@');
    (linky && !inner.contains(char::is_whitespace)).then_some(end + 1)
}

/// The constructs delimited by the same text at both ends, longest
/// delimiter first. The flag says whether the delimiter may open inside a
/// word.
const PAIRED: &[(&str, Role, bool)] = &[
    ("**", Role::Strong, true),
    ("__", Role::Strong, false),
    ("~~", Role::Strikethrough, true),
    ("*", Role::Emphasis, true),
    ("_", Role::Emphasis, false),
    ("$", Role::Math, true),
];

/// A construct delimited by the same text at both ends, where the opener is
/// not followed by a space and the closer is not preceded by one. That is
/// markdown's own rule for emphasis, and it is what keeps `2 * 3 * 4` and a
/// price in prose from turning into one long span.
fn paired(rest: &str, delim: &str) -> Option<usize> {
    if !rest.starts_with(delim) || rest[delim.len()..].starts_with(char::is_whitespace) {
        return None;
    }
    let end = find_at(rest, delim.len(), delim)?;
    let closes = !rest[..end].ends_with(char::is_whitespace) && end > delim.len();
    closes.then_some(end + delim.len())
}

// ---------------------------------------------------------------------------
// The tables.
// ---------------------------------------------------------------------------

/// The v1 set. More languages are a table each, which is the point of the
/// shape: nothing below here is code.
static LANGUAGES: &[Language] = &[
    Language {
        name: "autoit",
        aliases: &["au3", "autoit3"],
        rules: Rules::Tokens(AUTOIT),
    },
    Language {
        name: "c",
        aliases: &["h"],
        rules: Rules::Tokens(C),
    },
    Language {
        name: "cpp",
        aliases: &["c++", "cc", "cxx", "hpp", "hxx", "h++", "cplusplus"],
        rules: Rules::Tokens(CPP),
    },
    Language {
        name: "csharp",
        aliases: &["cs", "c#", "dotnet"],
        rules: Rules::Tokens(CSHARP),
    },
    Language {
        name: "python",
        aliases: &["py", "python3", "py3"],
        rules: Rules::Tokens(PYTHON),
    },
    Language {
        name: "markdown",
        aliases: &["md", "mkd", "mdown"],
        rules: Rules::Markdown,
    },
    Language {
        name: "rust",
        aliases: &["rs"],
        rules: Rules::Tokens(RUST),
    },
    Language {
        name: "shell",
        aliases: &["sh", "bash", "zsh", "ksh"],
        rules: Rules::Tokens(SHELL),
    },
    Language {
        name: "json",
        aliases: &["jsonc"],
        rules: Rules::Tokens(JSON),
    },
    Language {
        name: "toml",
        aliases: &[],
        rules: Rules::Tokens(TOML),
    },
    Language {
        name: "yaml",
        aliases: &["yml"],
        rules: Rules::Tokens(YAML),
    },
];

/// Rust. Added 2026-10-11, after the v1 six: emi is written in it and every
/// code block in emi's own documentation was keeping the plain look.
const RUST: Tokens = Tokens {
    keyword_sets: &[RUST_KEYWORDS, RUST_PRIMITIVES],
    line_comments: &["//"],
    // Rust's block comments nest and this scanner closes on the first `*/`.
    // Rare enough inside a fragment to leave as it is.
    block_comments: &[("/*", "*/")],
    strings: RUST_STRINGS,
    // `#[derive(Debug)]` and `#![allow(dead_code)]`, which run to the
    // matching bracket rather than to the first non-word character.
    directive_sigils: &['#'],
    raw_strings: Raw::Rust,
    // `'a'` is a character and `'a` is a lifetime.
    char_literal: true,
    ..TOKENS
};

const RUST_STRINGS: &[StringRule] = &[
    StringRule {
        prefixes: &["b", "c"],
        escape: true,
        ..STRING
    },
    StringRule {
        escape: true,
        ..STRING
    },
];

const RUST_KEYWORDS: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "const",
    "continue",
    "crate",
    "dyn",
    "else",
    "enum",
    "extern",
    "false",
    "fn",
    "for",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "macro_rules",
    "match",
    "mod",
    "move",
    "mut",
    "pub",
    "ref",
    "return",
    "self",
    "static",
    "struct",
    "super",
    "trait",
    "true",
    "type",
    "union",
    "unsafe",
    "use",
    "where",
    "while",
    "Self",
];

/// The primitive types. Not keywords to the compiler, and every bit as much
/// the language as `fn` is to someone reading a fragment of it.
const RUST_PRIMITIVES: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8", "u16",
    "u32", "u64", "u128", "usize",
];

/// POSIX shell and bash.
const SHELL: Tokens = Tokens {
    keyword_sets: &[SHELL_KEYWORDS],
    line_comments: &["#"],
    strings: SHELL_STRINGS,
    // `$VAR`, `$1`, `$?`: the sigil is part of the name, and what it names
    // comes from outside the script.
    ident_starts: &['$'],
    meta_starts: &['$'],
    // A `#` opens a comment only at the start of a word. Otherwise
    // `${#array}` and `http://host/path#anchor` take the rest of the line.
    comment_needs_word_start: true,
    ..TOKENS
};

/// A single-quoted shell string has no escapes whatsoever, which is the
/// whole point of it. `$'...'` is the form that does.
const SHELL_STRINGS: &[StringRule] = &[
    StringRule {
        prefixes: &["$"],
        open: "'",
        close: "'",
        escape: true,
        ..STRING
    },
    StringRule {
        open: "'",
        close: "'",
        ..STRING
    },
    StringRule {
        escape: true,
        multiline: true,
        ..STRING
    },
];

const SHELL_KEYWORDS: &[&str] = &[
    "alias", "break", "case", "continue", "coproc", "declare", "do", "done", "elif", "else",
    "esac", "eval", "exec", "exit", "export", "fi", "for", "function", "if", "in", "local",
    "readonly", "return", "select", "set", "shift", "source", "then", "time", "trap", "typeset",
    "unalias", "unset", "until", "while",
];

/// JSON, with no comments at all: `//` in a JSON file is a syntax error, and
/// painting it as a comment would say otherwise.
const JSON: Tokens = Tokens {
    keyword_sets: &[&["true", "false", "null"]],
    strings: &[StringRule {
        escape: true,
        ..STRING
    }],
    ..TOKENS
};

const TOML: Tokens = Tokens {
    keyword_sets: &[&["true", "false", "inf", "nan"]],
    line_comments: &["#"],
    strings: TOML_STRINGS,
    // `[table]` and `[[array.of.tables]]`, to the matching bracket.
    directive_sigils: &['['],
    ..TOKENS
};

/// Triple quotes before single ones, and a literal string takes no escapes:
/// in `'C:\path\'` the backslashes are backslashes, which is why TOML has
/// the form.
const TOML_STRINGS: &[StringRule] = &[
    StringRule {
        open: "\"\"\"",
        close: "\"\"\"",
        escape: true,
        multiline: true,
        ..STRING
    },
    StringRule {
        open: "'''",
        close: "'''",
        multiline: true,
        ..STRING
    },
    StringRule {
        escape: true,
        ..STRING
    },
    StringRule {
        open: "'",
        close: "'",
        ..STRING
    },
];

/// YAML. Keys are the whole shape of the thing, so they paint as meta: a
/// block of it without them highlights its strings and nothing else.
const YAML: Tokens = Tokens {
    keyword_sets: &[YAML_CONSTANTS],
    // YAML 1.1 reads `True`, `TRUE` and `true` as one word, and so does
    // every tool people actually feed these files to.
    fold_case: true,
    line_comments: &["#"],
    strings: YAML_STRINGS,
    // `&anchor` and `*alias`.
    ident_starts: &['&', '*'],
    meta_starts: &['&', '*'],
    comment_needs_word_start: true,
    key_before_colon: true,
    ..TOKENS
};

/// A single-quoted YAML string doubles the quote to escape it, the way AutoIt
/// and a C# verbatim string do. The double-quoted one takes backslashes.
const YAML_STRINGS: &[StringRule] = &[
    StringRule {
        escape: true,
        ..STRING
    },
    StringRule {
        open: "'",
        close: "'",
        doubled: true,
        ..STRING
    },
];

const YAML_CONSTANTS: &[&str] = &["true", "false", "null", "yes", "no", "on", "off"];

/// AutoIt. Keywords fold case because the language does: `If` and `IF` are
/// the same word, and script in the wild is written both ways.
const AUTOIT: Tokens = Tokens {
    keyword_sets: &[AUTOIT_KEYWORDS],
    fold_case: true,
    line_comments: &[";"],
    // Longest first: `#comments-start` would otherwise never be reached.
    block_comments: &[("#comments-start", "#comments-end"), ("#cs", "#ce")],
    strings: AUTOIT_STRINGS,
    // `$variable` and `@macro`. A sigil is part of the name in AutoIt, so an
    // identifier that keeps it is the identifier the script wrote.
    ident_starts: &['$', '@'],
    meta_starts: &['@'],
    directive_sigils: &['#'],
    angle_headers: true,
    ..TOKENS
};

/// No backslash escapes at all: AutoIt doubles the quote instead, and
/// `"C:\path\"` is a complete string ending in a backslash.
const AUTOIT_STRINGS: &[StringRule] = &[
    StringRule {
        open: "\"",
        close: "\"",
        doubled: true,
        ..STRING
    },
    StringRule {
        open: "'",
        close: "'",
        doubled: true,
        ..STRING
    },
];

const AUTOIT_KEYWORDS: &[&str] = &[
    "And",
    "ByRef",
    "Case",
    "Const",
    "ContinueCase",
    "ContinueLoop",
    "Default",
    "Dim",
    "Do",
    "Else",
    "ElseIf",
    "EndFunc",
    "EndIf",
    "EndSelect",
    "EndSwitch",
    "EndWith",
    "Enum",
    "Exit",
    "ExitLoop",
    "False",
    "For",
    "Func",
    "Global",
    "If",
    "In",
    "Local",
    "Next",
    "Not",
    "Null",
    "Or",
    "ReDim",
    "Return",
    "Select",
    "Static",
    "Step",
    "Switch",
    "Then",
    "To",
    "True",
    "Until",
    "Volatile",
    "WEnd",
    "While",
    "With",
];

const C: Tokens = Tokens {
    keyword_sets: &[C_KEYWORDS],
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    strings: C_STRINGS,
    directive_sigils: &['#'],
    angle_headers: true,
    ..TOKENS
};

/// C++ names C's keyword set rather than copying it; that is what a list of
/// sets is for.
const CPP: Tokens = Tokens {
    keyword_sets: &[C_KEYWORDS, CPP_KEYWORDS],
    raw_strings: Raw::Cpp,
    ..C
};

const C_STRINGS: &[StringRule] = &[
    StringRule {
        open: "\"",
        close: "\"",
        escape: true,
        ..STRING
    },
    StringRule {
        open: "'",
        close: "'",
        escape: true,
        ..STRING
    },
];

const C_KEYWORDS: &[&str] = &[
    "alignas",
    "alignof",
    "auto",
    "bool",
    "break",
    "case",
    "char",
    "const",
    "constexpr",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extern",
    "false",
    "float",
    "for",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "nullptr",
    "register",
    "restrict",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "static_assert",
    "struct",
    "switch",
    "thread_local",
    "true",
    "typedef",
    "typeof",
    "union",
    "unsigned",
    "void",
    "volatile",
    "while",
    "_Atomic",
    "_Bool",
    "_Complex",
    "_Generic",
    "_Imaginary",
    "_Noreturn",
    "_Static_assert",
    "_Thread_local",
];

const CPP_KEYWORDS: &[&str] = &[
    "and",
    "and_eq",
    "asm",
    "bitand",
    "bitor",
    "catch",
    "char8_t",
    "char16_t",
    "char32_t",
    "class",
    "co_await",
    "co_return",
    "co_yield",
    "compl",
    "concept",
    "const_cast",
    "consteval",
    "constinit",
    "decltype",
    "delete",
    "dynamic_cast",
    "explicit",
    "export",
    "friend",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "not",
    "not_eq",
    "operator",
    "or",
    "or_eq",
    "private",
    "protected",
    "public",
    "reinterpret_cast",
    "requires",
    "static_cast",
    "template",
    "this",
    "throw",
    "try",
    "typeid",
    "typename",
    "using",
    "virtual",
    "wchar_t",
    "xor",
    "xor_eq",
];

const CSHARP: Tokens = Tokens {
    keyword_sets: &[CSHARP_KEYWORDS, CSHARP_CONTEXTUAL],
    line_comments: &["//"],
    block_comments: &[("/*", "*/")],
    strings: CSHARP_STRINGS,
    // `@class` is a keyword used as a name; it scans as the identifier it is
    // and so never matches the keyword list.
    ident_starts: &['@'],
    directive_sigils: &['#'],
    ..TOKENS
};

const CSHARP_STRINGS: &[StringRule] = &[
    // A raw string literal, which takes no escapes at all.
    StringRule {
        open: "\"\"\"",
        close: "\"\"\"",
        multiline: true,
        ..STRING
    },
    // Verbatim, with or without interpolation: a backslash is a backslash
    // and a quote is doubled to be itself.
    StringRule {
        prefixes: &["@", "@$", "$@"],
        doubled: true,
        multiline: true,
        ..STRING
    },
    StringRule {
        prefixes: &["$"],
        escape: true,
        ..STRING
    },
    StringRule {
        escape: true,
        ..STRING
    },
    StringRule {
        open: "'",
        close: "'",
        escape: true,
        ..STRING
    },
];

const CSHARP_KEYWORDS: &[&str] = &[
    "abstract",
    "as",
    "base",
    "bool",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "checked",
    "class",
    "const",
    "continue",
    "decimal",
    "default",
    "delegate",
    "do",
    "double",
    "else",
    "enum",
    "event",
    "explicit",
    "extern",
    "false",
    "finally",
    "fixed",
    "float",
    "for",
    "foreach",
    "goto",
    "if",
    "implicit",
    "in",
    "int",
    "interface",
    "internal",
    "is",
    "lock",
    "long",
    "namespace",
    "new",
    "null",
    "object",
    "operator",
    "out",
    "override",
    "params",
    "private",
    "protected",
    "public",
    "readonly",
    "ref",
    "return",
    "sbyte",
    "sealed",
    "short",
    "sizeof",
    "stackalloc",
    "static",
    "string",
    "struct",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "uint",
    "ulong",
    "unchecked",
    "unsafe",
    "ushort",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
];

/// Words that are keywords only where the grammar expects one. The lexer
/// cannot tell, and paints them as keywords everywhere; a variable named
/// `value` picking up a keyword's color is a smaller error than `async` and
/// `await` reading as ordinary names.
const CSHARP_CONTEXTUAL: &[&str] = &[
    "add",
    "alias",
    "and",
    "ascending",
    "async",
    "await",
    "by",
    "descending",
    "dynamic",
    "equals",
    "from",
    "get",
    "global",
    "group",
    "init",
    "into",
    "join",
    "let",
    "nameof",
    "not",
    "notnull",
    "on",
    "or",
    "orderby",
    "partial",
    "record",
    "remove",
    "required",
    "scoped",
    "select",
    "set",
    "unmanaged",
    "var",
    "when",
    "where",
    "with",
    "yield",
];

const PYTHON: Tokens = Tokens {
    keyword_sets: &[PYTHON_KEYWORDS],
    line_comments: &["#"],
    strings: PYTHON_STRINGS,
    // A decorator. `#` is Python's comment, so the comment rule takes it
    // first and a directive sigil of `#` would never fire.
    directive_sigils: &['@'],
    ..TOKENS
};

/// Triple quotes before single ones, and a prefixed rule before the bare one
/// it would otherwise shadow.
const PYTHON_STRINGS: &[StringRule] = &[
    StringRule {
        prefixes: PYTHON_PREFIXES,
        open: "\"\"\"",
        close: "\"\"\"",
        escape: true,
        multiline: true,
        ..STRING
    },
    StringRule {
        open: "\"\"\"",
        close: "\"\"\"",
        escape: true,
        multiline: true,
        ..STRING
    },
    StringRule {
        prefixes: PYTHON_PREFIXES,
        open: "'''",
        close: "'''",
        escape: true,
        multiline: true,
        ..STRING
    },
    StringRule {
        open: "'''",
        close: "'''",
        escape: true,
        multiline: true,
        ..STRING
    },
    StringRule {
        prefixes: PYTHON_PREFIXES,
        escape: true,
        ..STRING
    },
    StringRule {
        escape: true,
        ..STRING
    },
    StringRule {
        prefixes: PYTHON_PREFIXES,
        open: "'",
        close: "'",
        escape: true,
        ..STRING
    },
    StringRule {
        open: "'",
        close: "'",
        escape: true,
        ..STRING
    },
];

/// Two-letter prefixes first: the longest match wins, and `rb"` read as `r`
/// plus `b"` would leave a stray identifier.
const PYTHON_PREFIXES: &[&str] = &["rb", "br", "fr", "rf", "r", "b", "f", "u"];

const PYTHON_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "case", "class",
    "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if",
    "import", "in", "is", "lambda", "match", "nonlocal", "not", "or", "pass", "raise", "return",
    "try", "type", "while", "with", "yield",
];

#[cfg(test)]
mod tests {
    use super::{highlight, language};
    use crate::core::model::Role;

    fn split(src: &str) -> Vec<String> {
        src.lines().map(str::to_string).collect()
    }

    /// One language's source, as `(role, text)` pairs per line.
    fn paint(info: &str, src: &str) -> Vec<Vec<(Role, String)>> {
        let lang = language(info).unwrap_or_else(|| panic!("no language for {info:?}"));
        highlight(lang, &split(src))
            .into_iter()
            .map(|spans| {
                spans
                    .into_iter()
                    .map(|span| (span.role, span.text))
                    .collect()
            })
            .collect()
    }

    /// Every run painted with one role, across all the lines.
    fn runs(painted: &[Vec<(Role, String)>], wanted: Role) -> Vec<String> {
        painted
            .iter()
            .flatten()
            .filter(|(role, _)| *role == wanted)
            .map(|(_, text)| text.clone())
            .collect()
    }

    /// A sample of each language, used by the invariant tests.
    const SAMPLES: &[(&str, &str)] = &[
        (
            "au3",
            "#include <Array.au3>\n; a comment\nFunc Main($sText)\n\tLocal $i = 0x1F\n\
             \tMsgBox(0, \"He said \"\"hi\"\"\", $sText & @CRLF)\nEndFunc\n",
        ),
        (
            "c",
            "#include <stdio.h>\n/* a block\n   comment */\nint main(void) {\n\
             \tprintf(\"%d\\n\", 42uL);\n\treturn 0;\n}\n",
        ),
        (
            "cpp",
            "auto s = R\"delim(a \") in a raw string)delim\";\n\
             constexpr long big = 1'000'000;\nclass Thing final {};\n",
        ),
        (
            "cs",
            "#region Setup\nvar path = @\"C:\\temp\\x\";\n\
             var greeting = $\"hello {name}\";\nint @class = 3;\n#endregion\n",
        ),
        (
            "py",
            "@functools.cache\ndef f(x: int = 3) -> str:\n    \"\"\"A docstring\n\
             spanning lines.\"\"\"\n    return f\"{x!r}\"  # a comment\n",
        ),
        (
            "md",
            "# A heading\n\n- a bullet with `code` and a [link](x.md)\n> quoted *text*\n\
             ```c\nint x = 1;\n```\n| a | b |\n|---|---|\n",
        ),
        (
            "rs",
            "#[derive(Debug)]\nstruct S<'a> { s: &'a str }\n\
             fn main() { let r = r#\"a \" b\"#; println!(\"{r}\"); }\n",
        ),
        (
            "sh",
            "#!/bin/sh\nset -eu\nfor f in \"$@\"; do\n  echo \"${#f} ${f}\" # count\ndone\n",
        ),
        (
            "json",
            "{\n  \"name\": \"emi\",\n  \"ok\": true,\n  \"n\": -1.5e3,\n  \"a\": [1, null]\n}\n",
        ),
        (
            "toml",
            "# a comment\n[package]\nname = \"emi\"\nedition = 2024\n\n[[bin]]\npath = 'src\\main.rs'\n",
        ),
        (
            "yaml",
            "name: tests\non:\n  push:\n    branches: [main]\njobs:\n  build:\n    steps:\n      - uses: actions/checkout@v4\n",
        ),
    ];

    #[test]
    fn an_info_string_names_a_language_by_any_of_its_spellings() {
        for (info, expected) in [
            ("au3", "autoit"),
            (".au3", "autoit"),
            ("AutoIt", "autoit"),
            ("C", "c"),
            ("c++", "cpp"),
            ("hpp", "cpp"),
            ("cs", "csharp"),
            ("C#", "csharp"),
            ("py", "python"),
            ("PYTHON", "python"),
            ("md", "markdown"),
            // The info string's own conventions for extra attributes.
            ("python,ignore", "python"),
            ("c {.numberLines}", "c"),
            ("markdown:no-wrap", "markdown"),
        ] {
            assert_eq!(
                language(info).map(|lang| lang.name),
                Some(expected),
                "{info:?}"
            );
        }
    }

    #[test]
    fn a_language_emi_does_not_know_is_left_unhighlighted() {
        // Guessing would be worse than the plain look. Go lexed by the C
        // tables would paint `func` as an identifier and leave a backtick
        // raw string running to the end of the block.
        for info in ["", "   ", "text", "go", "javascript", "html", "ruby"] {
            assert!(language(info).is_none(), "{info:?}");
        }
    }

    #[test]
    fn every_line_s_spans_add_up_to_exactly_that_line() {
        // A code row pans rather than wrapping, so a row whose spans do not
        // add up to its text pans to the wrong column, and a span lost in
        // the middle takes the rest of the line left with it.
        for (info, src) in SAMPLES {
            let lines = split(src);
            let painted = paint(info, src);
            assert_eq!(painted.len(), lines.len(), "{info}: row count");
            for (line, spans) in lines.iter().zip(&painted) {
                let joined: String = spans.iter().map(|(_, text)| text.as_str()).collect();
                assert_eq!(&joined, line, "{info}");
            }
        }
    }

    #[test]
    fn every_language_paints_something_other_than_plain_code() {
        // A table with a typo in it would still lex, and quietly produce the
        // unhighlighted look for every line.
        for (info, src) in SAMPLES {
            let painted = paint(info, src);
            let roles: Vec<Role> = painted
                .iter()
                .flatten()
                .map(|(role, _)| *role)
                .filter(|role| *role != Role::CodeBlock)
                .collect();
            assert!(roles.len() > 3, "{info}: only {roles:?}");
        }
    }

    #[test]
    fn autoit_folds_a_keyword_s_case_because_the_language_does() {
        let painted = paint("au3", "If $x Then\nENDIF\nfunc Main()\n");
        assert_eq!(
            runs(&painted, Role::CodeKeyword),
            ["If", "Then", "ENDIF", "func"]
        );
    }

    #[test]
    fn autoit_sigils_stay_part_of_the_name() {
        let painted = paint("au3", "Local $sText = @ScriptDir\n");
        // `$sText` is the identifier the script wrote, not `$` and a word.
        assert_eq!(runs(&painted, Role::CodeBlock).concat(), " $sText = ");
        // A macro is the toolchain's, not the program's.
        assert_eq!(runs(&painted, Role::CodeMeta), ["@ScriptDir"]);
    }

    #[test]
    fn autoit_doubles_a_quote_rather_than_escaping_it() {
        // `"He said ""hi"""` is one string, and the backslash in a path is a
        // backslash: AutoIt has no escapes at all.
        let painted = paint("au3", "$s = \"He said \"\"hi\"\"\"\n$p = \"C:\\x\\\"\n");
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["\"He said \"\"hi\"\"\"", "\"C:\\x\\\""]
        );
    }

    #[test]
    fn autoit_comments_both_ways() {
        let painted = paint("au3", "; just a line\n#cs\nnot code\n#ce\nExit\n");
        assert_eq!(
            runs(&painted, Role::CodeComment),
            ["; just a line", "#cs", "not code", "#ce"]
        );
        assert_eq!(runs(&painted, Role::CodeKeyword), ["Exit"]);
    }

    #[test]
    fn an_include_s_angle_brackets_name_a_header() {
        // The one place a directive line would otherwise lex as program
        // text: two comparisons around an identifier.
        for (info, src) in [("c", "#include <stdio.h>"), ("au3", "#include <Array.au3>")] {
            let painted = paint(info, src);
            assert_eq!(runs(&painted, Role::CodeMeta), ["#include"], "{info}");
            assert_eq!(runs(&painted, Role::CodeString).len(), 1, "{info}");
        }
        // A local include is already a string, and stays one.
        let painted = paint("au3", "#include \"mine.au3\"");
        assert_eq!(runs(&painted, Role::CodeString), ["\"mine.au3\""]);
        // `a < b` outside a directive is still two comparisons.
        let painted = paint("c", "if (a < b && c > d) {}");
        assert!(runs(&painted, Role::CodeString).is_empty());
    }

    #[test]
    fn a_directive_is_only_a_directive_at_the_head_of_a_line() {
        let painted = paint("c", "    #define X 1\nint y = a # b;\n");
        assert_eq!(runs(&painted, Role::CodeMeta), ["#define"]);
    }

    #[test]
    fn a_c_block_comment_carries_across_lines() {
        let painted = paint("c", "int a; /* one\ntwo */ int b;\nint c;\n");
        assert_eq!(runs(&painted, Role::CodeComment), ["/* one", "two */"]);
        // The line after the close is code again.
        assert_eq!(runs(&painted, Role::CodeKeyword), ["int", "int", "int"]);
    }

    #[test]
    fn a_c_character_literal_holding_a_quote_is_one_token() {
        let painted = paint("c", "char q = '\\''; char n = '\\n';");
        assert_eq!(runs(&painted, Role::CodeString), ["'\\''", "'\\n'"]);
    }

    #[test]
    fn numbers_keep_their_radix_separators_and_suffixes() {
        let painted = paint("c", "0x1Fu 1'000 3.14f 2e10 42ULL 1_000 .5\n");
        assert_eq!(
            runs(&painted, Role::CodeNumber),
            ["0x1Fu", "1'000", "3.14f", "2e10", "42ULL", "1_000", ".5"]
        );
    }

    #[test]
    fn a_zero_before_a_wide_character_is_a_number_and_not_a_panic() {
        // `0–1` is a zero and an en dash. The radix check used to slice the
        // byte after the zero, which is the middle of the dash. Found by
        // running the lexer over a corpus of real files.
        let painted = paint("py", "x = 0–1  # 0–1 scale\n");
        assert_eq!(runs(&painted, Role::CodeNumber), ["0", "1"]);
        assert_eq!(runs(&painted, Role::CodeComment), ["# 0–1 scale"]);
    }

    #[test]
    fn a_number_does_not_swallow_the_word_after_it() {
        // `1if x else 2` is legal Python, and a suffix rule of "letters that
        // follow a number" would paint the keyword as part of the number and
        // hide what the line does.
        let painted = paint("py", "y = 1if x else 2\n");
        assert_eq!(runs(&painted, Role::CodeNumber), ["1", "2"]);
        assert_eq!(runs(&painted, Role::CodeKeyword), ["if", "else"]);
    }

    #[test]
    fn a_cpp_raw_string_closes_only_on_its_own_delimiter() {
        let painted = paint(
            "cpp",
            "auto s = R\"x(a \" and a ) in here)x\";\nint n = 1;\n",
        );
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["R\"x(a \" and a ) in here)x\""]
        );
        assert_eq!(runs(&painted, Role::CodeKeyword), ["auto", "int"]);
    }

    #[test]
    fn a_cpp_raw_string_carries_across_lines() {
        let painted = paint("cpp", "auto s = R\"(one\ntwo)\";\nint n = 1;\n");
        assert_eq!(runs(&painted, Role::CodeString), ["R\"(one", "two)\""]);
        assert_eq!(runs(&painted, Role::CodeKeyword), ["auto", "int"]);
    }

    #[test]
    fn cpp_knows_both_its_own_keywords_and_c_s() {
        let painted = paint("cpp", "constexpr auto f() noexcept -> int;\n");
        assert_eq!(
            runs(&painted, Role::CodeKeyword),
            ["constexpr", "auto", "noexcept", "int"]
        );
        // And C does not know C++'s.
        let painted = paint("c", "constexpr auto f() noexcept -> int;\n");
        assert_eq!(
            runs(&painted, Role::CodeKeyword),
            ["constexpr", "auto", "int"]
        );
    }

    #[test]
    fn a_csharp_verbatim_string_is_not_escaped() {
        // `@"C:\temp\"` ends at the quote; reading the backslash as an
        // escape would run the string into the rest of the line.
        let painted = paint("cs", "var p = @\"C:\\temp\\\";\nvar q = \"a\\\"b\";\n");
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["@\"C:\\temp\\\"", "\"a\\\"b\""]
        );
    }

    #[test]
    fn a_csharp_verbatim_identifier_is_a_name_and_not_a_keyword() {
        let painted = paint("cs", "int @class = 3;\nint value = 4;\n");
        assert_eq!(runs(&painted, Role::CodeKeyword), ["int", "int"]);
        assert!(runs(&painted, Role::CodeBlock).concat().contains("@class"));
    }

    #[test]
    fn a_csharp_interpolated_string_is_one_string() {
        let painted = paint("cs", "var s = $\"hello {name}\";\n");
        assert_eq!(runs(&painted, Role::CodeString), ["$\"hello {name}\""]);
    }

    #[test]
    fn a_python_docstring_carries_across_lines() {
        let painted = paint(
            "py",
            "def f():\n    \"\"\"One\n    two\n    \"\"\"\n    pass\n",
        );
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["\"\"\"One", "    two", "    \"\"\""]
        );
        assert_eq!(runs(&painted, Role::CodeKeyword), ["def", "pass"]);
    }

    #[test]
    fn a_python_string_prefix_belongs_to_the_string() {
        let painted = paint("py", "a = rb\"raw\"\nb = f\"{x}\"\nc = R'''x'''\n");
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["rb\"raw\"", "f\"{x}\"", "R'''x'''"]
        );
    }

    #[test]
    fn a_python_decorator_keeps_its_dotted_name() {
        let painted = paint("py", "@app.route(\"/x\")\ndef x(): pass\n");
        assert_eq!(runs(&painted, Role::CodeMeta), ["@app.route"]);
        assert_eq!(runs(&painted, Role::CodeString), ["\"/x\""]);
    }

    #[test]
    fn a_rust_lifetime_is_not_an_unterminated_character_literal() {
        // The reason Rust was not in the v1 set with a borrowed C table: a
        // `'a` that opened a literal would paint the rest of the line, and
        // every line after it, as a string.
        let painted = paint("rs", "fn f<'a>(s: &'a str) -> char { 'x' }\n");
        assert_eq!(runs(&painted, Role::CodeString), ["'x'"]);
        assert_eq!(
            runs(&painted, Role::CodeKeyword),
            ["fn", "str", "char"],
            "and the line is still lexed after the lifetime"
        );
    }

    #[test]
    fn a_rust_character_literal_holds_one_character_or_one_escape() {
        let painted = paint(
            "rs",
            "let a = 'x'; let b = '\\n'; let c = '\\''; let d = '\\u{1F600}';\n",
        );
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["'x'", "'\\n'", "'\\''", "'\\u{1F600}'"]
        );
    }

    #[test]
    fn a_rust_raw_string_closes_on_its_own_hashes() {
        let painted = paint("rs", "let s = r#\"a \" inside\"#;\nlet t = r\"plain\";\n");
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["r#\"a \" inside\"#", "r\"plain\""]
        );
    }

    #[test]
    fn a_rust_attribute_is_the_toolchains_and_paints_whole() {
        // `#[derive(Debug)]` painted as `#[derive` plus some operators would
        // say the parentheses are program text.
        let painted = paint(
            "rs",
            "#![allow(dead_code)]\n#[derive(Debug, Clone)]\nstruct S;\n",
        );
        assert_eq!(
            runs(&painted, Role::CodeMeta),
            ["#![allow(dead_code)]", "#[derive(Debug, Clone)]"]
        );
        assert_eq!(runs(&painted, Role::CodeKeyword), ["struct"]);
    }

    #[test]
    fn rust_primitives_read_as_part_of_the_language() {
        let painted = paint("rust", "let n: u32 = 1; let s: &str = \"x\";\n");
        assert_eq!(
            runs(&painted, Role::CodeKeyword),
            ["let", "u32", "let", "str"]
        );
    }

    #[test]
    fn a_shell_hash_is_a_comment_only_at_the_start_of_a_word() {
        // `${#array}` is a length and `url#anchor` is a fragment. Reading
        // either as a comment takes the rest of the line with it.
        let painted = paint("sh", "echo ${#names} # how many\ncurl http://host/p#frag\n");
        assert_eq!(runs(&painted, Role::CodeComment), ["# how many"]);
        let second: String = painted[1].iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(second, "curl http://host/p#frag");
    }

    #[test]
    fn a_shell_single_quoted_string_has_no_escapes() {
        // `'\''` is not an escape: the string ends at the second quote.
        let painted = paint("bash", "echo 'a \\ b' \"c $HOME\"\n");
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["'a \\ b'", "\"c $HOME\""]
        );
    }

    #[test]
    fn a_shell_variable_keeps_its_sigil_and_reads_as_the_outside() {
        let painted = paint("sh", "export PATH=$HOME/bin:$1\n");
        assert_eq!(runs(&painted, Role::CodeKeyword), ["export"]);
        assert_eq!(runs(&painted, Role::CodeMeta), ["$HOME", "$1"]);
    }

    #[test]
    fn shell_control_flow_reads_as_keywords() {
        let painted = paint("sh", "if [ -f x ]; then echo y; else echo n; fi\n");
        assert_eq!(
            runs(&painted, Role::CodeKeyword),
            ["if", "then", "else", "fi"]
        );
    }

    #[test]
    fn json_has_no_comments_because_json_has_no_comments() {
        // A `//` here is a syntax error in the file, and painting it as a
        // comment would tell the reader the opposite.
        let painted = paint("json", "{\"a\": 1, \"b\": // not a comment\n");
        assert!(runs(&painted, Role::CodeComment).is_empty());
        assert_eq!(runs(&painted, Role::CodeString), ["\"a\"", "\"b\""]);
        assert_eq!(runs(&painted, Role::CodeNumber), ["1"]);
    }

    #[test]
    fn json_constants_are_the_only_words_in_it() {
        let painted = paint("json", "{\"ok\": true, \"gone\": null, \"n\": -2.5e3}\n");
        assert_eq!(runs(&painted, Role::CodeKeyword), ["true", "null"]);
        assert_eq!(runs(&painted, Role::CodeNumber), ["2.5e3"]);
    }

    #[test]
    fn a_toml_table_header_paints_whole() {
        let painted = paint(
            "toml",
            "[server.http]\nport = 8080\n\n[[hosts]]\nname = \"a\"\n",
        );
        assert_eq!(
            runs(&painted, Role::CodeMeta),
            ["[server.http]", "[[hosts]]"]
        );
        assert_eq!(runs(&painted, Role::CodeNumber), ["8080"]);
    }

    #[test]
    fn a_toml_literal_string_keeps_its_backslashes() {
        // The form exists so a Windows path does not need doubling.
        let painted = paint("toml", "path = 'C:\\temp\\x'\nre = \"a\\tb\"\n");
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["'C:\\temp\\x'", "\"a\\tb\""]
        );
    }

    #[test]
    fn a_yaml_key_is_the_shape_of_the_file() {
        let painted = paint("yaml", "name: emi\nversion: 1\nnested:\n  inner: true\n");
        assert_eq!(
            runs(&painted, Role::CodeMeta),
            ["name", "version", "nested", "inner"]
        );
        assert_eq!(runs(&painted, Role::CodeKeyword), ["true"]);
    }

    #[test]
    fn a_yaml_list_item_still_holds_a_key() {
        let painted = paint(
            "yml",
            "steps:\n  - uses: actions/checkout@v4\n  - run: make test\n",
        );
        // The marker and the key that follows it are both structure, and
        // adjacent runs of one role are one span.
        assert_eq!(runs(&painted, Role::CodeMeta), ["steps", "- uses", "- run"]);
    }

    #[test]
    fn a_yaml_constant_folds_its_case_and_a_url_is_not_a_key() {
        let painted = paint(
            "yaml",
            "debug: TRUE\nwatch: Off\nsee: http://example.com/x\n",
        );
        assert_eq!(runs(&painted, Role::CodeKeyword), ["TRUE", "Off"]);
        // `http` is a key only if its colon is followed by a space.
        assert_eq!(runs(&painted, Role::CodeMeta), ["debug", "watch", "see"]);
    }

    #[test]
    fn a_yaml_anchor_and_alias_read_as_structure() {
        let painted = paint("yaml", "base: &defaults\n  a: 1\nuse: *defaults\n");
        assert!(runs(&painted, Role::CodeMeta).contains(&"&defaults".to_string()));
        assert!(runs(&painted, Role::CodeMeta).contains(&"*defaults".to_string()));
    }

    #[test]
    fn a_yaml_single_quoted_string_doubles_its_quote() {
        let painted = paint("yaml", "msg: 'it''s here'\nother: \"a\\\"b\"\n");
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["'it''s here'", "\"a\\\"b\""]
        );
    }

    #[test]
    fn a_stray_quote_does_not_recolour_the_rest_of_the_block() {
        // An unterminated single-line literal is a broken literal. What is
        // there paints as a string and the next line starts clean.
        let painted = paint("c", "char *s = \"oops;\nint n = 1;\n");
        assert_eq!(runs(&painted, Role::CodeString), ["\"oops;"]);
        assert_eq!(runs(&painted, Role::CodeKeyword), ["char", "int"]);
    }

    #[test]
    fn a_literal_left_open_at_the_end_of_a_block_just_ends() {
        // A fragment is the normal case for a code block, and half a
        // docstring must not panic or lose a row.
        let painted = paint("py", "x = \"\"\"unfinished\nand so is this\n");
        assert_eq!(painted.len(), 2);
        assert_eq!(
            runs(&painted, Role::CodeString),
            ["\"\"\"unfinished", "and so is this"]
        );
    }

    #[test]
    fn multibyte_text_inside_a_token_does_not_split_a_character() {
        // Every scan walks bytes, so a character that is not one byte wide
        // is where a slice would panic.
        for (info, src) in [
            ("c", "/* é ✓ */ int x = 1; // ✓\n"),
            ("py", "s = \"héllo ✓\"  # ✓ a note\n"),
            ("au3", "$s = \"héllo\" ; ✓\n"),
            ("md", "# Héading ✓\n\n- a ✓ bullet with `é`\n"),
        ] {
            let painted = paint(info, src);
            for (line, spans) in split(src).iter().zip(&painted) {
                let joined: String = spans.iter().map(|(_, text)| text.as_str()).collect();
                assert_eq!(&joined, line, "{info}");
            }
        }
    }

    #[test]
    fn a_blank_line_in_a_block_is_still_a_row() {
        // Pushing a span drops empty text, so a blank line lexes to nothing
        // and a row with no spans is a row the layout may drop.
        let painted = paint("c", "int a;\n\nint b;\n");
        assert_eq!(painted.len(), 3);
        assert_eq!(painted[1], vec![(Role::CodeBlock, String::new())]);
    }

    #[test]
    fn markdown_paints_a_heading_whole_and_a_gutter_marker_alone() {
        let painted = paint("md", "## A heading\n- a bullet\n1. an item\n> quoted\n");
        assert_eq!(runs(&painted, Role::Heading(2)), ["## A heading"]);
        assert_eq!(runs(&painted, Role::ListBullet), ["- "]);
        assert_eq!(runs(&painted, Role::ListNumber), ["1. "]);
        assert_eq!(runs(&painted, Role::BlockQuote), ["> "]);
        // The gutter's text keeps being lexed, and stays code.
        assert!(runs(&painted, Role::CodeBlock).contains(&"a bullet".to_string()));
    }

    #[test]
    fn markdown_paints_an_inline_construct_whole() {
        let painted = paint(
            "md",
            "a `code span`, a [link](x.md), **strong**, *soft*, ~~gone~~, $x+1$, [[note]]\n",
        );
        assert_eq!(runs(&painted, Role::InlineCode), ["`code span`"]);
        assert_eq!(runs(&painted, Role::Link), ["[link](x.md)", "[[note]]"]);
        assert_eq!(runs(&painted, Role::Strong), ["**strong**"]);
        assert_eq!(runs(&painted, Role::Emphasis), ["*soft*"]);
        assert_eq!(runs(&painted, Role::Strikethrough), ["~~gone~~"]);
        assert_eq!(runs(&painted, Role::Math), ["$x+1$"]);
    }

    #[test]
    fn markdown_does_not_turn_arithmetic_into_emphasis() {
        // The opener may not be followed by a space, which is markdown's own
        // rule and the reason prose survives.
        let painted = paint("md", "2 * 3 * 4 and a_b_c and 5 $ 6\n");
        assert!(runs(&painted, Role::Emphasis).is_empty());
        assert!(runs(&painted, Role::Math).is_empty());
    }

    #[test]
    fn a_fence_inside_a_markdown_block_keeps_to_itself() {
        // The nesting case: the inner fence's content is not markdown, and
        // the text after the inner block is markdown again.
        let painted = paint(
            "md",
            "# Outer\n\n```c\n# not a heading\nint x = 1;\n```\n\n# Inner done\n",
        );
        assert_eq!(runs(&painted, Role::CodeMeta), ["```c", "```"]);
        assert_eq!(
            runs(&painted, Role::Heading(1)),
            ["# Outer", "# Inner done"]
        );
        // The fenced lines are code, not markdown, so nothing in them is a
        // heading or a keyword.
        assert!(runs(&painted, Role::CodeKeyword).is_empty());
    }

    #[test]
    fn markdown_paints_a_table_s_pipes_and_leaves_its_cells_alone() {
        let painted = paint("md", "| a | `b` |\n|---|:-:|\n");
        assert_eq!(runs(&painted, Role::Table), ["|", "|", "|", "|---|:-:|"]);
        assert_eq!(runs(&painted, Role::InlineCode), ["`b`"]);
    }

    #[test]
    fn markdown_paints_a_task_box_and_a_thematic_break() {
        let painted = paint("md", "- [ ] todo\n- [x] done\n\n---\n");
        assert_eq!(runs(&painted, Role::TaskList), ["[ ]", "[x]"]);
        assert_eq!(runs(&painted, Role::ThematicBreak), ["---"]);
    }
}

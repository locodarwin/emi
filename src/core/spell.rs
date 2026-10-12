//! Spelling, as diagnostics.
//!
//! The checker is a program on `PATH` that reads words on stdin and prints
//! the ones it does not know, which is what `hunspell -l` and `aspell list`
//! both do. emi tokenizes the prose itself and sends one word per line, so
//! what comes back is a word it sent and can be found again; it never asks
//! the checker to tokenize, because then a reported word would have to be
//! searched for in text the checker split by its own rules.
//!
//! Only prose is checked: plain, emphasized, strong, struck and linked text,
//! headings and table cells. Never code, math, a URL, frontmatter, or the
//! inside of an embed, whose problems belong to its own file.
//!
//! Every answer is kept per word, so the first pass over a document costs
//! one process and a freshen that adds no new word costs nothing.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::core::diag::{Diagnostic, Severity};
use crate::core::model::{RenderedDoc, Role};

/// A program that reads words on stdin and prints the misspelled ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checker {
    pub program: String,
    pub args: Vec<String>,
}

impl Checker {
    /// The name to use when talking about this checker.
    pub fn label(&self) -> String {
        if self.args.is_empty() {
            self.program.clone()
        } else {
            format!("{} {}", self.program, self.args.join(" "))
        }
    }
}

/// The checkers emi probes for, in order. hunspell first because it is what
/// LibreOffice, Firefox and most distributions ship dictionaries for.
pub const CHECKERS: &[(&str, &[&str])] = &[("hunspell", &["-l"]), ("aspell", &["list"])];

/// The checkers by name, for the message when none is installed.
pub fn looked_for() -> String {
    let names: Vec<&str> = CHECKERS.iter().map(|(program, _)| *program).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// The first checker on `PATH`, or `None`.
pub fn probe() -> Option<Checker> {
    probe_in(std::env::var_os("PATH").as_deref())
}

fn probe_in(path: Option<&std::ffi::OsStr>) -> Option<Checker> {
    CHECKERS
        .iter()
        .find(|(program, _)| on_path(program, path))
        .map(|(program, args)| Checker {
            program: (*program).to_string(),
            args: args.iter().map(|arg| (*arg).to_string()).collect(),
        })
}

/// A configured command template: the first word is the program and the
/// rest are its arguments. Split on whitespace and nothing else, like
/// `pdf_command`. `None` for an empty template.
pub fn from_command(template: &str) -> Option<Checker> {
    let mut words = template.split_whitespace();
    let program = words.next()?.to_string();
    Some(Checker {
        program,
        args: words.map(String::from).collect(),
    })
}

/// Whether `program` can be run: an executable file somewhere on `path`,
/// or a path to one.
fn on_path(program: &str, path: Option<&std::ffi::OsStr>) -> bool {
    let candidate = Path::new(program);
    if candidate.components().count() > 1 {
        return is_executable(candidate);
    }
    let Some(path) = path else {
        return false;
    };
    std::env::split_paths(path).any(|dir| is_executable(&dir.join(program)))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// What emi knows about spelling: the checker, the user's own words, and
/// every answer the checker has given so far.
#[derive(Debug, Default)]
pub struct Spell {
    /// The checker, or `None` when spelling is off, nothing was found, or
    /// the one found failed and is not asked again.
    pub checker: Option<Checker>,
    /// Whether the config turned the pass on.
    pub enabled: bool,
    /// Where the user's own words live, one per line.
    pub words_path: Option<PathBuf>,
    /// Why the checker is `None` when it should not be, for the overlay.
    pub error: Option<String>,
    /// Every word asked about or added: `true` is accepted.
    known: HashMap<String, bool>,
}

impl Spell {
    /// Spelling off: nothing is checked and nothing is spawned.
    pub fn off() -> Spell {
        Spell::default()
    }

    /// Set up from the config: `enabled`, the optional command template, and
    /// the word list path. A configured command that is not installed is an
    /// error rather than a reason to fall back on the probe: setting it was
    /// the act of choosing. The word list is read now; a missing one is
    /// fine, a word list is something most people never write.
    pub fn new(enabled: bool, command: Option<&str>, words_path: Option<PathBuf>) -> Spell {
        let mut spell = Spell {
            enabled,
            words_path,
            ..Spell::default()
        };
        if !enabled {
            return spell;
        }
        match command.map(str::trim).filter(|text| !text.is_empty()) {
            Some(template) => match from_command(template) {
                Some(checker) if on_path(&checker.program, std::env::var_os("PATH").as_deref()) => {
                    spell.checker = Some(checker);
                }
                Some(checker) => {
                    spell.error = Some(format!(
                        "spell_command: {} not found on PATH",
                        checker.program
                    ));
                }
                None => {}
            },
            None => spell.checker = probe(),
        }
        spell.load_words();
        spell
    }

    /// Read the word list, accepting every word in it. Blank lines and
    /// `#` comments are skipped.
    fn load_words(&mut self) {
        let Some(path) = &self.words_path else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        for word in text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            self.known.insert(word.to_string(), true);
        }
    }

    /// Append `word` to the word list and accept it from now on. The
    /// directory is created if it is not there yet, like the session's.
    pub fn add_word(&mut self, word: &str) -> Result<(), String> {
        let word = word.trim();
        if word.is_empty() {
            return Err("nothing to add".to_string());
        }
        let Some(path) = &self.words_path else {
            return Err("no config directory for a word list".to_string());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|err| format!("cannot write {}: {err}", path.display()))?;
        writeln!(file, "{word}")
            .map_err(|err| format!("cannot write {}: {err}", path.display()))?;
        self.known.insert(word.to_string(), true);
        Ok(())
    }

    /// What the diagnostics overlay says about spelling in its title.
    pub fn label(&self) -> Option<String> {
        if !self.enabled {
            return None;
        }
        if let Some(error) = &self.error {
            return Some(error.clone());
        }
        match &self.checker {
            Some(checker) => Some(format!("spelling: {}", checker.label())),
            None => Some(format!("no {} on PATH", looked_for())),
        }
    }

    /// Whether `word` is accepted, by an earlier answer or by the word list.
    /// A capitalized word is also accepted by its lowercase form, so adding
    /// `comrak` covers the `Comrak` that starts a sentence.
    fn accepted(&self, word: &str) -> Option<bool> {
        // The lowercase form is consulted before the word's own answer, so
        // adding `comrak` to the list overrides the `Comrak` the checker
        // already turned down.
        if is_capitalized(word)
            && let Some(&true) = self.known.get(&word.to_lowercase())
        {
            return Some(true);
        }
        self.known.get(word).copied()
    }

    /// The misspellings in `doc`, as diagnostics in line order. Spawns the
    /// checker once, over the words it has not been asked about, and not at
    /// all when there are none.
    pub fn check(&mut self, doc: &RenderedDoc) -> Vec<Diagnostic> {
        if self.checker.is_none() {
            return Vec::new();
        }
        let found = words_of(doc);
        let mut unknown: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        for (_, word) in &found {
            if self.accepted(word).is_none() && seen.insert(word.as_str()) {
                unknown.push(word);
            }
        }
        if !unknown.is_empty() {
            let checker = self.checker.clone().expect("checked above");
            match ask(&checker, &unknown) {
                Ok(misspelled) => {
                    for word in &unknown {
                        self.known
                            .insert((*word).to_string(), !misspelled.contains(*word));
                    }
                }
                Err(error) => {
                    // Installed and broken is reported, not retried on
                    // every freshen: a dictionary that is not there will
                    // not be there next time either.
                    self.error = Some(format!("{}: {error}", checker.label()));
                    self.checker = None;
                    return Vec::new();
                }
            }
        }
        let mut out = Vec::new();
        let mut reported = HashSet::new();
        for (line, word) in found {
            if self.accepted(&word) == Some(false) && reported.insert((line, word.clone())) {
                out.push(Diagnostic {
                    line,
                    severity: Severity::Warning,
                    message: format!("spelling: {word}"),
                    word: Some(word),
                });
            }
        }
        out.sort_by_key(|diagnostic| diagnostic.line);
        out
    }
}

/// Run the checker over `words`, one per line, and collect what it prints.
fn ask(checker: &Checker, words: &[&str]) -> Result<HashSet<String>, String> {
    let mut child = Command::new(&checker.program)
        .args(&checker.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| err.to_string())?;
    {
        let mut stdin = child.stdin.take().expect("stdin was piped");
        let mut input = String::with_capacity(words.len() * 8);
        for word in words {
            input.push_str(word);
            input.push('\n');
        }
        // A checker that closes its input early is not an error here; what
        // it printed is read below and what it said is read after.
        let _ = stdin.write_all(input.as_bytes());
    }
    let output = child.wait_with_output().map_err(|err| err.to_string())?;
    if !output.status.success() && !output.stderr.is_empty() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(stderr.lines().next().unwrap_or("failed").trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect())
}

/// The words of the document's prose, each with the source line it is on,
/// in document order.
pub fn words_of(doc: &RenderedDoc) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for row in &doc.rows {
        // Embedded rows are another file's text and claim this file's
        // directive line; their spelling is that file's problem.
        if row.spans.iter().any(|span| span.role == Role::Embed) {
            continue;
        }
        for span in row.spans.iter().filter(|span| is_prose(span.role)) {
            out.extend(
                words(&span.text)
                    .into_iter()
                    .map(|word| (row.source_line, word.to_string())),
            );
        }
    }
    out
}

/// The roles whose text is prose.
fn is_prose(role: Role) -> bool {
    matches!(
        role,
        Role::Plain
            | Role::Heading(_)
            | Role::Emphasis
            | Role::Strong
            | Role::Strikethrough
            | Role::Link
            | Role::TableHeader
    )
}

/// The words in one span of text, in order.
///
/// A word is a run of letters, with an apostrophe allowed between two of
/// them (`don't`, `o'clock`). A hyphen separates words. A whitespace-
/// delimited chunk is skipped whole if it looks like something other than a
/// word - a path, a URL, a version, an email, an identifier - which is any
/// chunk holding a digit, a `/`, `\`, `@`, `:`, `_`, `#`, `&`, `=`, or a `.`
/// with a letter after it. A word is skipped if it is one letter, all
/// capitals (an acronym) or has a capital after its first letter (a name
/// or an identifier): a checker knows none of those and all of them are
/// meant.
pub fn words(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for chunk in text.split_whitespace() {
        if looks_like_not_a_word(chunk) {
            continue;
        }
        let chars: Vec<(usize, char)> = chunk.char_indices().collect();
        let mut start: Option<usize> = None;
        for (index, &(byte, ch)) in chars.iter().enumerate() {
            let is_letter = ch.is_alphabetic();
            let is_inner_apostrophe = matches!(ch, '\'' | '\u{2019}')
                && index > 0
                && chars[index - 1].1.is_alphabetic()
                && chars
                    .get(index + 1)
                    .is_some_and(|(_, next)| next.is_alphabetic());
            if is_letter || is_inner_apostrophe {
                if start.is_none() {
                    start = Some(byte);
                }
            } else if let Some(from) = start.take() {
                push_word(&mut out, &chunk[from..byte]);
            }
        }
        if let Some(from) = start {
            push_word(&mut out, &chunk[from..]);
        }
    }
    out
}

fn looks_like_not_a_word(chunk: &str) -> bool {
    let mut chars = chunk.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_ascii_digit() || matches!(ch, '/' | '\\' | '@' | ':' | '_' | '#' | '&' | '=') {
            return true;
        }
        if ch == '.' && chars.peek().is_some_and(|next| next.is_alphanumeric()) {
            return true;
        }
    }
    false
}

fn push_word<'a>(out: &mut Vec<&'a str>, word: &'a str) {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return;
    };
    let rest: Vec<char> = chars.collect();
    if rest.is_empty() {
        return;
    }
    let all_caps = first.is_uppercase() && rest.iter().all(|c| !c.is_lowercase());
    let inner_capital = rest.iter().any(|c| c.is_uppercase());
    if all_caps || inner_capital {
        return;
    }
    out.push(word);
}

fn is_capitalized(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(char::is_uppercase) && chars.all(|c| !c.is_uppercase())
}

#[cfg(test)]
mod tests {
    use super::{Checker, Spell, from_command, looked_for, probe_in, words, words_of};
    use crate::core::md::render;
    use std::path::PathBuf;

    #[test]
    fn words_are_runs_of_letters_with_inner_apostrophes() {
        assert_eq!(
            words("Hello, world's end. Don\u{2019}t \"quote\" (this)"),
            vec!["Hello", "world's", "end", "Don\u{2019}t", "quote", "this"]
        );
        assert_eq!(
            words("well-known rock'n'roll 'quoted'"),
            vec!["well", "known", "rock'n'roll", "quoted"]
        );
        assert_eq!(words("Ärger über école"), vec!["Ärger", "über", "école"]);
    }

    #[test]
    fn chunks_that_are_not_words_are_skipped_whole() {
        assert!(words("file.md e.g. http://x.y v1.2 user@host a_b #tag k=v C:\\x").is_empty());
        // A sentence-ending dot is fine; a dot with a letter after it is not.
        assert_eq!(
            words("the end. The start"),
            vec!["the", "end", "The", "start"]
        );
    }

    #[test]
    fn acronyms_names_and_single_letters_are_skipped() {
        assert_eq!(
            words("NASA and DokuWiki or iPhone, a I x"),
            vec!["and", "or"]
        );
        // A capitalized word is a word; a sentence starts with one.
        assert_eq!(words("Capital Words"), vec!["Capital", "Words"]);
    }

    #[test]
    fn only_prose_is_collected_and_with_its_line() {
        let doc = render(
            "# Titel\n\nSome *wrods* and `code` and [a lnk](http://x.y) $x+y$\n\n```\nnot checkd\n```\n\n| hdr | two |\n| --- | --- |\n| cel | 1 |\n",
        );
        let found = words_of(&doc);
        let as_text: Vec<(usize, &str)> = found.iter().map(|(l, w)| (*l, w.as_str())).collect();
        assert!(as_text.contains(&(1, "Titel")), "{as_text:?}");
        assert!(as_text.contains(&(3, "wrods")), "{as_text:?}");
        assert!(as_text.contains(&(3, "lnk")), "{as_text:?}");
        assert!(as_text.contains(&(9, "hdr")), "{as_text:?}");
        assert!(as_text.contains(&(11, "cel")), "{as_text:?}");
        assert!(
            !as_text
                .iter()
                .any(|(_, w)| *w == "code" || *w == "checkd" || *w == "http"),
            "{as_text:?}"
        );
    }

    #[test]
    fn a_command_template_splits_on_whitespace() {
        assert_eq!(
            from_command("  hunspell -d en_GB -l "),
            Some(Checker {
                program: "hunspell".to_string(),
                args: vec!["-d".to_string(), "en_GB".to_string(), "-l".to_string()],
            })
        );
        assert_eq!(from_command("   "), None);
        assert_eq!(looked_for(), "hunspell or aspell");
    }

    #[test]
    fn the_probe_finds_nothing_on_an_empty_path() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(probe_in(Some(dir.path().as_os_str())), None);
        assert_eq!(probe_in(None), None);
    }

    /// A checker that knows exactly the words it is told, and counts its runs.
    fn fake_checker(dir: &std::path::Path, misspelled: &[&str]) -> Checker {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("fake-spell");
        let pattern = misspelled.join("|");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho run >> \"{}\"\ngrep -x -E '{pattern}'\nexit 0\n",
                dir.join("runs").display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        Checker {
            program: script.to_string_lossy().into_owned(),
            args: Vec::new(),
        }
    }

    fn runs(dir: &std::path::Path) -> usize {
        std::fs::read_to_string(dir.join("runs"))
            .map(|t| t.lines().count())
            .unwrap_or(0)
    }

    #[test]
    fn misspellings_become_diagnostics_and_answers_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut spell = Spell {
            checker: Some(fake_checker(dir.path(), &["helo", "wrold"])),
            enabled: true,
            words_path: Some(dir.path().join("words")),
            ..Spell::default()
        };
        let doc = render("helo there\n\nthe wrold and helo again\n");
        let found = spell.check(&doc);
        let lines: Vec<(usize, &str)> =
            found.iter().map(|d| (d.line, d.message.as_str())).collect();
        assert_eq!(
            lines,
            vec![
                (1, "spelling: helo"),
                (3, "spelling: wrold"),
                (3, "spelling: helo")
            ]
        );
        assert_eq!(found[0].word.as_deref(), Some("helo"));
        assert_eq!(runs(dir.path()), 1);
        // The same words again: no process.
        spell.check(&doc);
        assert_eq!(runs(dir.path()), 1);
        // A new word: one process, over that word alone.
        let doc = render("helo there newword\n");
        assert_eq!(spell.check(&doc).len(), 1);
        assert_eq!(runs(dir.path()), 2);
    }

    #[test]
    fn an_added_word_is_written_and_accepted_in_either_case() {
        let dir = tempfile::tempdir().unwrap();
        let words_path = dir.path().join("sub").join("words");
        let mut spell = Spell {
            checker: Some(fake_checker(dir.path(), &["comrak", "Comrak"])),
            enabled: true,
            words_path: Some(words_path.clone()),
            ..Spell::default()
        };
        let doc = render("comrak is here. Comrak parses.\n");
        assert_eq!(spell.check(&doc).len(), 2);
        spell.add_word("comrak").unwrap();
        assert_eq!(std::fs::read_to_string(&words_path).unwrap(), "comrak\n");
        assert!(spell.check(&doc).is_empty());
        // And a fresh Spell reads the list back.
        let mut again = Spell::new(
            true,
            Some(&fake_checker(dir.path(), &["comrak", "Comrak"]).program),
            Some(words_path),
        );
        assert!(again.check(&doc).is_empty());
    }

    #[test]
    fn a_configured_checker_that_is_missing_is_an_error_not_a_probe() {
        let spell = Spell::new(true, Some("no-such-checker-anywhere -l"), None);
        assert!(spell.checker.is_none());
        assert_eq!(
            spell.label().as_deref(),
            Some("spell_command: no-such-checker-anywhere not found on PATH")
        );
        let off = Spell::new(
            false,
            Some("no-such-checker-anywhere"),
            Some(PathBuf::from("/nowhere")),
        );
        assert!(off.label().is_none());
        assert!(off.checker.is_none());
    }

    #[test]
    fn a_checker_that_fails_is_reported_once_and_not_asked_again() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("broken");
        std::fs::write(&script, "#!/bin/sh\necho 'no dictionary' >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut spell = Spell {
            checker: Some(Checker {
                program: script.to_string_lossy().into_owned(),
                args: Vec::new(),
            }),
            enabled: true,
            ..Spell::default()
        };
        assert!(spell.check(&render("some words\n")).is_empty());
        assert!(spell.checker.is_none());
        assert!(
            spell.label().unwrap().ends_with(": no dictionary"),
            "{:?}",
            spell.label()
        );
    }
}

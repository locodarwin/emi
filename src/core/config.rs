//! The user's configuration file.
//!
//! emi reads `$XDG_CONFIG_HOME/emi/config.toml`, falling back to
//! `~/.config/emi/config.toml`. One path on every platform: the XDG
//! specification would put state under `~/.local/state`, but a TUI with one
//! settings file and one session file is simpler with one rule.
//!
//! Two failure modes, deliberately different:
//!
//! - A **missing** file is not an error. emi runs on its defaults, which is
//!   what happens on a fresh machine and after `rm`.
//! - An **unrecognized key** is an error that names the file and the key. A
//!   config file exists so that a keybinding can be changed; a typo in one
//!   that silently falls back to the default is the failure this file is
//!   meant to prevent, so it is reported instead of swallowed.
//!
//! Precedence between sources is settled: a command-line flag beats
//! `EMI_KEYMAP`, which beats this file, which beats the built-in default. The
//! flag has to win or it is not a flag.
//!
//! Nothing here touches a terminal, so the whole parsing and resolution path
//! is unit-testable headless.

use std::collections::BTreeMap;

use crossterm::event::{KeyCode, KeyModifiers};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::core::keys::Key;

/// A user's resolved bindings, one table per mode.
///
/// A short `Vec` per mode rather than a map, because `Key` wraps crossterm
/// types that are not `Ord` and a hand-rolled ordering would be arbitrary. A
/// user has a handful of overrides, so a scan is not worth optimising away.
/// The two modes stay apart: the same key can mean one thing while reading
/// and another while typing, which is the whole point of having both tables.
#[derive(Debug, Clone, Default)]
pub struct Resolved {
    pub normal: Vec<(Key, String)>,
    pub insert: Vec<(Key, String)>,
}

/// Find the command name bound to a key in the given mode, if any.
pub fn lookup(
    bindings: &Resolved,
    code: KeyCode,
    modifiers: KeyModifiers,
    editor: bool,
) -> Option<&str> {
    let table = if editor {
        &bindings.insert
    } else {
        &bindings.normal
    };
    table
        .iter()
        .find(|(key, _)| key.matches(code, modifiers))
        .map(|(_, command)| command.as_str())
}

/// Which keymap the editor and reader respond to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Keymap {
    #[default]
    Vim,
    /// Modeless: the CUA-style keys, arrows and a dedicated toggle. `cua`
    /// is the same word, in the file as on the command line.
    #[serde(alias = "cua")]
    Modeless,
}

impl Keymap {
    /// Parse a name from the command line or the environment.
    pub fn parse(name: &str) -> Option<Keymap> {
        match name.trim().to_ascii_lowercase().as_str() {
            "vim" => Some(Keymap::Vim),
            "modeless" | "cua" => Some(Keymap::Modeless),
            _ => None,
        }
    }

    /// The name shown in diagnostics and in the status line.
    pub fn label(self) -> &'static str {
        match self {
            Keymap::Vim => "vim",
            Keymap::Modeless => "modeless",
        }
    }
}

/// A built-in theme by name. Milestone 5 task 2 defines what each one looks
/// like; the name is a config value from here on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeName {
    /// The look emi has always shipped: a dark theme in the Catppuccin family.
    /// `catppuccin` names it too, in the file as on the command line.
    #[default]
    #[serde(alias = "catppuccin")]
    Default,
    Light,
    Minimal,
}

impl ThemeName {
    pub fn parse(name: &str) -> Option<ThemeName> {
        match name.trim().to_ascii_lowercase().as_str() {
            "default" | "catppuccin" => Some(ThemeName::Default),
            "light" => Some(ThemeName::Light),
            "minimal" => Some(ThemeName::Minimal),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeName::Default => "default",
            ThemeName::Light => "light",
            ThemeName::Minimal => "minimal",
        }
    }

    /// Every built-in theme, for the palette and for `:help`.
    pub fn all() -> [ThemeName; 3] {
        [ThemeName::Default, ThemeName::Light, ThemeName::Minimal]
    }
}

/// The user's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Which keymap the session uses.
    pub keymap: Keymap,
    /// Which built-in theme to paint with.
    pub theme: ThemeName,
    /// Whether a newly opened view soft-wraps. `z` still toggles per view.
    pub wrap: bool,
    /// Whether emi asks the terminal for mouse events: the wheel scrolls,
    /// a click moves the focus, follows a link or ticks a checkbox.
    ///
    /// On by default, and worth knowing why it has a switch at all: while
    /// emi is holding the mouse, the terminal's own click-and-drag text
    /// selection is emi's instead. Most terminals still give it back on
    /// Shift-drag, and `:copy` and `y` do not need the mouse, but anyone who
    /// selects with the mouse by habit can have it back with `mouse = false`.
    pub mouse: bool,
    /// Whether prose is spellchecked into the diagnostics. On by default;
    /// with no checker on `PATH` it quietly does nothing and `D` says so.
    pub spell: bool,
    /// A command that replaces the checker probe: a program that reads words
    /// on stdin, one per line, and prints the ones it does not know. The
    /// first word is the program and the rest are its arguments, split on
    /// whitespace and nothing else. Set when the probe picks a tool you did
    /// not want, or when the one you want needs a dictionary named:
    /// `hunspell -d en_GB -l`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spell_command: Option<String>,
    /// Whether pictures are drawn inline, for a terminal that can. `auto`
    /// reads the environment for kitty, Ghostty, WezTerm or Konsole and says
    /// no under tmux; `kitty` says yes regardless; `off` keeps placeholders.
    pub images: Images,
    /// Columns a tab character occupies in the editor. A tab in the source is
    /// one character to the buffer and to every cursor position; this is how
    /// many cells it is drawn across.
    pub tab_width: usize,
    /// Directory the file browser and picker start from. Defaults to the
    /// directory of the first file opened.
    pub root: Option<PathBuf>,
    /// Keybinding overrides. Milestone 5 task 4.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keys: Option<Bindings>,
    /// Export settings. Milestone 6 task 7.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export: Option<Export>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            keymap: Keymap::Vim,
            theme: ThemeName::Default,
            // Milestone 2 settled wrap on by default.
            wrap: true,
            mouse: true,
            spell: true,
            spell_command: None,
            images: Images::Auto,
            tab_width: 4,
            root: None,
            keys: None,
            export: None,
        }
    }
}

/// Whether emi draws pictures inline over the kitty graphics protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Images {
    /// Decide from the environment.
    #[default]
    Auto,
    /// Draw, whatever the environment says.
    Kitty,
    /// Placeholders only.
    Off,
}

/// What the export commands do, for the parts that are a matter of taste or
/// of what the machine has installed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Export {
    /// A command template that replaces emi's converter probe entirely:
    /// the first word is the program and the rest are its arguments, with
    /// `{html}` and `{pdf}` standing in for the two paths. Split on
    /// whitespace and nothing else, so a path with a space in it belongs in
    /// a placeholder rather than in the template.
    ///
    /// Set when the probe picks a tool you did not want, or when the one you
    /// want needs arguments - a base URL, a page size, a sandbox flag.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_command: Option<String>,
}

/// Resolve the keymap from every source that can set it, in precedence order:
/// an explicit command-line flag, then `EMI_KEYMAP`, then the config file's
/// own value, then the built-in default (which the file already holds).
///
/// Kept pure and here rather than in the argument parser so the precedence is
/// one testable rule instead of an ordering spread across `main`.
///
/// An unrecognized `EMI_KEYMAP` is an error rather than a silent fallback,
/// for the same reason an unknown config key is: a typo in the environment
/// that quietly leaves the keymap on vim looks identical to having set it.
pub fn resolve_keymap(
    flag: Option<Keymap>,
    env: Option<&str>,
    file: Keymap,
) -> Result<Keymap, String> {
    if let Some(flag) = flag {
        return Ok(flag);
    }
    match env {
        // An exported-but-empty value is a shell artifact, not an override.
        None | Some("") => Ok(file),
        Some(name) if name.trim().is_empty() => Ok(file),
        Some(name) => Keymap::parse(name)
            .ok_or_else(|| format!("EMI_KEYMAP: {name:?} is not a keymap (try vim or modeless)")),
    }
}

/// A user's keybinding overrides, by mode.
///
/// Each table maps a written key to a command *name*, not to a variant: names
/// are what the command table and the `:` line use, so one spelling works in
/// all three places. An unknown name is rejected at startup by
/// [`unknown_command`] rather than left as a binding that silently does
/// nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bindings {
    /// Keys handled while reading the rendered document.
    pub normal: BTreeMap<String, String>,
    /// Keys handled while typing into the source.
    pub insert: BTreeMap<String, String>,
}

impl Bindings {
    /// Whether the user has overridden anything at all.
    pub fn is_empty(&self) -> bool {
        self.normal.is_empty() && self.insert.is_empty()
    }

    /// The table for a mode, as name-and-key pairs.
    ///
    /// `None` means "no override"; `Some` means the mode was named, so its
    /// keys should be consulted.
    pub fn for_editor(&self, editor: bool) -> Option<&BTreeMap<String, String>> {
        let table = if editor { &self.insert } else { &self.normal };
        (!table.is_empty()).then_some(table)
    }
}

/// One window's place in the saved session: which view it shows and how the
/// splits divide the screen.
///
/// Stored as fractions of the window's extent rather than as cell counts, so a
/// session saved on a wide terminal restores sensibly on a narrow one and the
/// other way round. The split tree is not replayed literally; it is described
/// by each window's rectangle, which is enough to rebuild the same shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionWindow {
    /// The buffer index this window shows.
    pub view: usize,
    /// Left edge, as a fraction of the width.
    pub x: f64,
    /// Top edge, as a fraction of the height.
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A saved session: the files that were open, where the windows were, and
/// where the cursor was in each view.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Session {
    /// Files that were open, in buffer order. Paths are absolute so a session
    /// restores the same files regardless of where emi is started.
    pub files: Vec<PathBuf>,
    /// One entry per view, in view order.
    pub views: Vec<SessionView>,
    /// Which view had focus.
    pub active: usize,
    /// The window layout, one entry per visible window.
    pub windows: Vec<SessionWindow>,
}

/// One view's position in a saved session.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SessionView {
    /// Which file this view shows, as an index into `Session::files`.
    pub file: usize,
    /// 1-based source line the cursor was on.
    pub line: usize,
    /// 0-based char column.
    pub col: usize,
    /// Display row at the top of the viewport.
    pub scroll: usize,
    pub x_scroll: usize,
    pub wrap: bool,
}

/// Why a session file could not be used.
#[derive(Debug)]
pub enum SessionError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Parse {
        path: PathBuf,
        message: String,
    },
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::Io { path, source } => {
                write!(f, "cannot read {}: {source}", path.display())
            }
            SessionError::Parse { path, message } => {
                write!(f, "{}: {message}", path.display())
            }
        }
    }
}

impl std::error::Error for SessionError {}

/// The session file path, beside the config file.
pub fn session_path_from(xdg: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    config_path_from(xdg, home).map(|config| config.with_file_name("session.toml"))
}

/// The user's own words for the spellchecker, beside the config file:
/// `words`, one per line.
pub fn words_path() -> Option<PathBuf> {
    config_path().map(|config| config.with_file_name("words"))
}

/// Where sessions live, resolved from the environment.
pub fn session_path() -> Option<PathBuf> {
    session_path_from(
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

/// Write a session. The directory is created if it is not already there.
pub fn save_session(session: &Session, path: &Path) -> Result<(), SessionError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| SessionError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let text = toml::to_string_pretty(session).map_err(|err| SessionError::Parse {
        path: path.to_path_buf(),
        message: err.to_string(),
    })?;
    std::fs::write(path, text).map_err(|source| SessionError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Read a session, or `None` when there is none. A corrupt file is an error
/// rather than a silent start from scratch: losing a session quietly is worse
/// than saying so and letting the user delete it.
pub fn load_session(path: &Path) -> Result<Option<Session>, SessionError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(SessionError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    toml::from_str(&text)
        .map(Some)
        .map_err(|err| SessionError::Parse {
            path: path.to_path_buf(),
            message: err.to_string(),
        })
}

/// Remove a saved session. Missing is not an error.
pub fn clear_session(path: &Path) -> Result<(), SessionError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(SessionError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// A keybinding override that could not be read.
#[derive(Debug)]
pub struct BindingError {
    /// The mode the binding was under.
    pub mode: &'static str,
    /// The key as written.
    pub key: String,
    /// Why it was rejected.
    pub problem: String,
}

impl std::fmt::Display for BindingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "keys.{}: {:?} is not usable - {}",
            self.mode, self.key, self.problem
        )
    }
}

/// Resolve every written key in `bindings` to a real key.
///
/// Only the key is checked here; the command name it points at is checked by
/// [`unknown_command`], which needs the command table and therefore cannot
/// live in `core`.
///
/// Returns the first problem rather than all of them: a config file is fixed
/// one thing at a time, and a list of forty errors for a copy-pasted block is
/// less useful than the first one.
pub fn resolve_bindings(bindings: &Bindings) -> Result<Resolved, BindingError> {
    let mut normal = Vec::new();
    let mut insert = Vec::new();
    for (mode, table, into) in [
        ("normal", &bindings.normal, &mut normal),
        ("insert", &bindings.insert, &mut insert),
    ] {
        for (written, command) in table {
            let Some(key) = Key::parse(written) else {
                return Err(BindingError {
                    mode,
                    key: written.clone(),
                    problem: "not a key name".to_string(),
                });
            };
            into.push((key, command.clone()));
        }
    }
    Ok(Resolved { normal, insert })
}

/// The first binding whose command name is not one emi has, if any.
///
/// Separate from [`resolve_bindings`] because the list of names comes from the
/// command table, which lives above `core`; the caller supplies it. A name
/// that matches nothing would otherwise be a binding that parses, loads and
/// then silently does nothing when pressed - the exact failure the config
/// file reports rather than swallows everywhere else.
pub fn unknown_command(bindings: &Bindings, known: &[&str]) -> Option<BindingError> {
    for (mode, table) in [("normal", &bindings.normal), ("insert", &bindings.insert)] {
        for (written, command) in table {
            if !known.contains(&command.as_str()) {
                return Some(BindingError {
                    mode,
                    key: written.clone(),
                    problem: format!("{command:?} is not a command"),
                });
            }
        }
    }
    None
}

/// Why a config file could not be used.
#[derive(Debug)]
pub enum ConfigError {
    /// The file exists but could not be read.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The file is not valid TOML, or has a key or value emi does not know.
    Parse { path: PathBuf, message: String },
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Io { path, source } => {
                write!(f, "cannot read {}: {source}", path.display())
            }
            ConfigError::Parse { path, message } => {
                write!(f, "{}: {message}", path.display())
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// The config file path, from `XDG_CONFIG_HOME` when set and `~/.config`
/// otherwise.
///
/// Returns `None` when neither is available, which is a machine with no
/// discoverable home rather than a reason to fail.
pub fn config_path() -> Option<PathBuf> {
    config_path_from(
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

/// The path computation with the environment supplied, so it can be tested
/// without touching process-global state.
pub fn config_path_from(xdg: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    // Both variables must be absolute. A relative value resolved against the
    // process's working directory would make the settings depend on where emi
    // happens to be run from, which is not something a settings file should
    // ever do.
    let base = match xdg {
        Some(path) if path.is_absolute() => path,
        _ => match home {
            Some(path) if path.is_absolute() => path.join(".config"),
            _ => return None,
        },
    };
    Some(base.join("emi").join("config.toml"))
}

/// Load the config file, falling back to the defaults when there is none.
///
/// Returns an error only for a file that exists and cannot be used.
pub fn load() -> Result<Config, ConfigError> {
    match config_path() {
        Some(path) => load_from(&path),
        None => Ok(Config::default()),
    }
}

/// Load one specific config file. A missing file yields the defaults.
pub fn load_from(path: &Path) -> Result<Config, ConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Config::default());
        }
        Err(source) => {
            return Err(ConfigError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    let mut config = parse(&text, path)?;
    // A config file is exactly where someone writes a tilde, and nothing
    // else expands one: a shell does it before a program ever sees the
    // word, and there is no shell here.
    config.root = config.root.map(|root| {
        expand_home(
            &root,
            std::env::var_os("HOME").map(PathBuf::from).as_deref(),
        )
    });
    Ok(config)
}

/// A leading `~` replaced with the home directory.
///
/// Only a leading one, and only when it is the whole first component: `~` and
/// `~/notes` expand, `~other/notes` is another user's home directory and not
/// something emi can resolve, and a `~` anywhere else in a path is an
/// ordinary character. With no home directory to use, the path is left as it
/// was written, which at least makes the mistake visible.
pub fn expand_home(path: &Path, home: Option<&Path>) -> PathBuf {
    let Some(home) = home else {
        return path.to_path_buf();
    };
    let text = path.to_string_lossy();
    match text.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) => match rest.strip_prefix('/') {
            Some(tail) => home.join(tail),
            None => path.to_path_buf(),
        },
        None => path.to_path_buf(),
    }
}

/// Parse config text, reporting failures against `path` so the message names
/// the file the user actually has to edit.
pub fn parse(text: &str, path: &Path) -> Result<Config, ConfigError> {
    let config: Config = toml::from_str(text).map_err(|err| ConfigError::Parse {
        path: path.to_path_buf(),
        message: err.message().to_string(),
    })?;
    // A key that cannot be parsed is caught here rather than being carried as
    // a string that quietly matches nothing at runtime.
    if let Some(bindings) = &config.keys {
        resolve_bindings(bindings).map_err(|err| ConfigError::Parse {
            path: path.to_path_buf(),
            message: err.to_string(),
        })?;
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::{
        Bindings, Config, ConfigError, Keymap, ThemeName, config_path_from, expand_home, load_from,
        parse, resolve_keymap, unknown_command,
    };
    use std::path::{Path, PathBuf};

    #[test]
    fn a_leading_tilde_in_a_path_is_the_home_directory() {
        let home = PathBuf::from("/home/someone");
        let expand = |text: &str| expand_home(Path::new(text), Some(home.as_path()));
        assert_eq!(expand("~/notes"), PathBuf::from("/home/someone/notes"));
        assert_eq!(expand("~"), home);
        // Another user's home is not emi's to resolve, and a tilde that is
        // not the first component is an ordinary character in a file name.
        assert_eq!(expand("~other/notes"), PathBuf::from("~other/notes"));
        assert_eq!(expand("/srv/~/notes"), PathBuf::from("/srv/~/notes"));
        assert_eq!(expand("notes/~x"), PathBuf::from("notes/~x"));
        // An absolute path is already what it says.
        assert_eq!(expand("/var/notes"), PathBuf::from("/var/notes"));
        // With no home directory the path is left as written, so the mistake
        // is visible rather than turned into something else.
        assert_eq!(
            expand_home(Path::new("~/notes"), None),
            PathBuf::from("~/notes")
        );
    }

    #[test]
    fn the_file_takes_the_aliases_the_command_line_takes() {
        // `--keymap cua` and `--theme catppuccin` have worked since milestone
        // 5, and the same words in the file were rejected as unknown
        // variants. One spelling that works in one place and not the other
        // is a trap, and the fix is an alias rather than a second parser.
        let config = parse_ok("keymap = \"cua\"\ntheme = \"catppuccin\"\n");
        assert_eq!(config.keymap, Keymap::Modeless);
        assert_eq!(config.theme, ThemeName::Default);
    }

    fn parse_ok(text: &str) -> Config {
        parse(text, Path::new("config.toml")).expect("should parse")
    }

    #[test]
    fn the_defaults_are_the_ones_milestones_one_to_four_settled() {
        let config = Config::default();
        assert_eq!(config.keymap, Keymap::Vim, "vim is the default keymap");
        assert_eq!(config.theme, ThemeName::Default);
        assert!(config.wrap, "wrap defaults on");
        assert_eq!(config.tab_width, 4);
        assert_eq!(config.root, None, "the tree root follows the first file");
    }

    #[test]
    fn an_empty_file_is_the_defaults() {
        assert_eq!(parse_ok(""), Config::default());
        assert_eq!(parse_ok("# just a comment\n"), Config::default());
    }

    #[test]
    fn each_setting_can_be_set_on_its_own() {
        let config = parse_ok(
            r#"
keymap = "modeless"
theme = "light"
wrap = false
tab_width = 8
root = "/tmp/notes"
"#,
        );
        assert_eq!(config.keymap, Keymap::Modeless);
        assert_eq!(config.theme, ThemeName::Light);
        assert!(!config.wrap);
        assert_eq!(config.tab_width, 8);
        assert_eq!(config.root, Some(PathBuf::from("/tmp/notes")));
    }

    #[test]
    fn the_vim_keymap_is_the_default_when_other_settings_are_present() {
        let config = parse_ok("tab_width = 2\n");
        assert_eq!(config.keymap, Keymap::Vim);
        assert_eq!(config.tab_width, 2);
    }

    #[test]
    fn a_misspelled_key_is_reported_rather_than_ignored() {
        let err = parse("wrap = true\nwarp = false\n", Path::new("/x/config.toml"))
            .expect_err("should reject an unknown key");
        match err {
            ConfigError::Parse { path, message } => {
                assert_eq!(path, PathBuf::from("/x/config.toml"));
                assert!(
                    message.contains("warp"),
                    "the message should name the key: {message}"
                );
            }
            other => panic!("expected a parse error, got {other:?}"),
        }
    }

    #[test]
    fn a_misspelled_value_is_reported_too() {
        let err = parse("keymap = \"modalless\"\n", Path::new("config.toml"))
            .expect_err("should reject an unknown value");
        assert!(format!("{err}").contains("modalless"), "{err}");
    }

    #[test]
    fn the_error_names_the_file_the_user_has_to_edit() {
        let err = parse(
            "nope = 1\n",
            Path::new("/home/someone/.config/emi/config.toml"),
        )
        .expect_err("should reject");
        let message = err.to_string();
        assert!(
            message.contains("/home/someone/.config/emi/config.toml"),
            "{message}"
        );
    }

    #[test]
    fn malformed_toml_is_a_parse_error_not_a_panic() {
        let err = parse("keymap = \n", Path::new("config.toml")).expect_err("should reject");
        assert!(matches!(err, ConfigError::Parse { .. }));
    }

    #[test]
    fn xdg_config_home_wins_when_it_is_absolute() {
        let path = config_path_from(
            Some(PathBuf::from("/xdg")),
            Some(PathBuf::from("/home/someone")),
        )
        .expect("a path");
        assert_eq!(path, PathBuf::from("/xdg/emi/config.toml"));
    }

    #[test]
    fn home_is_the_fallback() {
        let path = config_path_from(None, Some(PathBuf::from("/home/someone"))).expect("a path");
        assert_eq!(path, PathBuf::from("/home/someone/.config/emi/config.toml"));
    }

    #[test]
    fn a_relative_xdg_config_home_is_ignored() {
        // A relative value must be ignored, since resolving it against the
        // process's working directory would make the settings depend on where
        // emi happens to be run from.
        let path = config_path_from(
            Some(PathBuf::from("relative/xdg")),
            Some(PathBuf::from("/home/someone")),
        )
        .expect("a path");
        assert_eq!(path, PathBuf::from("/home/someone/.config/emi/config.toml"));
    }

    #[test]
    fn no_usable_environment_is_not_a_path() {
        assert_eq!(config_path_from(None, None), None);
        // A relative home is no better than a relative XDG value.
        assert_eq!(
            config_path_from(None, Some(PathBuf::from("relative"))),
            None
        );
        // And a relative XDG value with no usable home is still nothing.
        assert_eq!(
            config_path_from(Some(PathBuf::from("relative")), None),
            None
        );
    }

    #[test]
    fn a_missing_file_loads_the_defaults() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("nothing-here.toml");
        assert_eq!(
            load_from(&path).expect("a missing file is not an error"),
            Config::default()
        );
    }

    #[test]
    fn a_real_file_round_trips_through_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "keymap = \"modeless\"\ntheme = \"minimal\"\ntab_width = 2\n",
        )
        .expect("write");
        let config = load_from(&path).expect("load");
        assert_eq!(config.keymap, Keymap::Modeless);
        assert_eq!(config.theme, ThemeName::Minimal);
        assert_eq!(config.tab_width, 2);
    }

    #[test]
    fn a_config_round_trips_through_serialization() {
        // What emi writes for a future `:config write` has to read back
        // identically.
        let config = Config {
            keymap: Keymap::Modeless,
            theme: ThemeName::Light,
            root: Some(PathBuf::from("/tmp/x")),
            ..Config::default()
        };
        let text = toml::to_string_pretty(&config).expect("serialize");
        assert_eq!(parse_ok(&text), config);
    }

    #[test]
    fn keymap_and_theme_names_round_trip() {
        for keymap in [Keymap::Vim, Keymap::Modeless] {
            assert_eq!(Keymap::parse(keymap.label()), Some(keymap));
        }
        for theme in ThemeName::all() {
            assert_eq!(ThemeName::parse(theme.label()), Some(theme));
        }
        assert_eq!(Keymap::parse("nope"), None);
        assert_eq!(ThemeName::parse("nope"), None);
        // The spellings a user is likely to try.
        assert_eq!(Keymap::parse("CUA"), Some(Keymap::Modeless));
        assert_eq!(ThemeName::parse("Catppuccin"), Some(ThemeName::Default));
    }

    #[test]
    fn the_keymap_flag_beats_everything() {
        let resolved =
            resolve_keymap(Some(Keymap::Modeless), Some("vim"), Keymap::Vim).expect("resolves");
        assert_eq!(resolved, Keymap::Modeless);
    }

    #[test]
    fn the_environment_beats_the_config_file() {
        let resolved = resolve_keymap(None, Some("modeless"), Keymap::Vim).expect("resolves");
        assert_eq!(resolved, Keymap::Modeless);
    }

    #[test]
    fn the_config_file_is_used_when_nothing_else_says_otherwise() {
        assert_eq!(
            resolve_keymap(None, None, Keymap::Modeless).expect("resolves"),
            Keymap::Modeless
        );
    }

    #[test]
    fn an_empty_environment_value_is_not_an_override() {
        // An EMI_KEYMAP set to nothing is a shell that exported it empty; it
        // should not shadow the config file.
        assert_eq!(
            resolve_keymap(None, Some(""), Keymap::Modeless).expect("resolves"),
            Keymap::Modeless
        );
    }

    #[test]
    fn a_mistyped_environment_value_is_reported() {
        let err = resolve_keymap(None, Some("modalless"), Keymap::Vim).expect_err("should reject");
        assert!(err.contains("EMI_KEYMAP"), "{err}");
        assert!(err.contains("modalless"), "{err}");
    }

    #[test]
    fn a_binding_naming_a_command_that_does_not_exist_is_rejected() {
        // The names emi knows come from the command table; a plausible-looking
        // name that is not in it would otherwise load cleanly and then do
        // nothing when the key is pressed.
        let mut bindings = Bindings::default();
        bindings.normal.insert("g".to_string(), "down".to_string());
        let err = unknown_command(&bindings, &["scroll-down", "top"]).expect("should reject");
        assert_eq!(err.mode, "normal");
        assert_eq!(err.key, "g");
        assert!(err.problem.contains("down"), "{}", err.problem);
        assert!(
            err.to_string().contains("keys.normal"),
            "the message names the table to edit: {err}"
        );
    }

    #[test]
    fn a_binding_naming_a_real_command_is_accepted() {
        let mut bindings = Bindings::default();
        bindings
            .normal
            .insert("G".to_string(), "bottom".to_string());
        bindings
            .insert
            .insert("ctrl-u".to_string(), "undo".to_string());
        assert!(unknown_command(&bindings, &["bottom", "undo"]).is_none());
    }

    #[test]
    fn the_insert_table_is_checked_too() {
        let mut bindings = Bindings::default();
        bindings
            .insert
            .insert("ctrl-y".to_string(), "nonsense".to_string());
        let err = unknown_command(&bindings, &["undo"]).expect("should reject");
        assert_eq!(err.mode, "insert");
    }
}

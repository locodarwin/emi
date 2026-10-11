//! The command table: every action emi can be asked to perform, as one record
//! each.
//!
//! Milestone 4 grew the actions into match statements in the dispatchers.
//! That works, but it means an action has no single description, no key hint,
//! and nowhere to be listed from - so "everything is reachable" cannot be
//! checked, only asserted. This module is that place instead: one enum
//! variant per action, one [`Command::all`] table, and one `run` that knows
//! how to perform it.
//!
//! Three things reach every command as a result:
//!
//! - The `:` command line, which resolves a name and runs it.
//! - The command palette, which fuzzy-matches over the table.
//! - Milestone 5 task 4's keymap remapping, which maps a key to a command.
//!
//! So a command's name is a real identifier, not a display string: it has to
//! be the same word in all three places.

use crate::app::{App, Mode, SplitMode};
use crate::window::Direction;

/// What running a command did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// It ran. The event loop carries on.
    Done,
    /// emi should leave.
    Quit,
    /// The command does not apply right now - nothing was opened, nothing
    /// changed. The palette uses this to close rather than pretend.
    Unavailable,
}

/// Every action emi can be asked to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    // -- file --
    Save,
    SaveAll,
    Quit,
    QuitForce,
    CopyPlain,
    CopyAnsi,
    CopySource,
    ExportHtml,
    ExportPdf,
    // -- windows and views --
    NextView,
    PreviousView,
    SplitBelow,
    SplitRight,
    CloseWindow,
    KeepOnly,
    NextWindow,
    PreviousWindow,
    Equalize,
    // -- reading --
    ScrollDown,
    ScrollUp,
    PageDown,
    PageUp,
    Top,
    Bottom,
    ToggleWrap,
    ToggleFrontmatter,
    Outline,
    NextHeading,
    FootnoteJump,
    ImagePath,
    PreviousHeading,
    Search,
    Stats,
    Diagnostics,
    Links,
    Replace,
    ToggleTask,
    // -- files --
    Picker,
    Browser,
    CrossFileSearch,
    // -- editing --
    EnterEdit,
    BackToReading,
    Undo,
    Redo,
    YankLine,
    Paste,
    PasteBefore,
    CopySelection,
    // -- appearance --
    ThemeDefault,
    ThemeLight,
    ThemeMinimal,
    KeymapVim,
    KeymapModeless,
    SaveSession,
    ClearSession,
}

/// One row of the command table: the command, the name it is invoked by, a
/// sentence describing it, and the key that already reaches it, if any.
pub struct Spec {
    pub command: Command,
    pub name: &'static str,
    pub description: &'static str,
    /// The keys that reach this command today, for the palette's right column.
    pub keys: &'static str,
}

/// The table, in the order the palette lists it with an empty query.
///
/// Grouped by what the action is about rather than alphabetised, so the
/// palette reads as a menu. With a query it fuzzy-matches instead.
pub const TABLE: &[Spec] = &[
    Spec {
        command: Command::Save,
        name: "save",
        description: "Write this file",
        keys: "Ctrl-S",
    },
    Spec {
        command: Command::SaveAll,
        name: "save-all",
        description: "Write every changed file",
        keys: "",
    },
    Spec {
        command: Command::Quit,
        name: "quit",
        description: "Leave, asking about unsaved changes",
        keys: "q",
    },
    Spec {
        command: Command::QuitForce,
        name: "quit-force",
        description: "Leave without writing anything",
        keys: ":q!",
    },
    Spec {
        command: Command::CopyPlain,
        name: "copy-plain",
        description: "Copy the rendered view as plain text",
        keys: "",
    },
    Spec {
        command: Command::CopyAnsi,
        name: "copy-ansi",
        description: "Copy the rendered view with colour",
        keys: "",
    },
    Spec {
        command: Command::CopySource,
        name: "copy-source",
        description: "Copy the raw source",
        keys: "",
    },
    Spec {
        command: Command::ExportHtml,
        name: "export-html",
        description: "Write this file as standalone HTML",
        keys: "",
    },
    Spec {
        command: Command::ExportPdf,
        name: "export-pdf",
        description: "Write this file as a PDF, through a converter",
        keys: "",
    },
    Spec {
        command: Command::NextView,
        name: "next-view",
        description: "Focus the next view",
        keys: "Tab",
    },
    Spec {
        command: Command::PreviousView,
        name: "previous-view",
        description: "Focus the previous view",
        keys: "Shift-Tab",
    },
    Spec {
        command: Command::SplitBelow,
        name: "split-below",
        description: "Split the window below",
        keys: "Ctrl-W s",
    },
    Spec {
        command: Command::SplitRight,
        name: "split-right",
        description: "Split the window to the right",
        keys: "Ctrl-W v",
    },
    Spec {
        command: Command::CloseWindow,
        name: "close-window",
        description: "Close the focused window",
        keys: "Ctrl-W q",
    },
    Spec {
        command: Command::KeepOnly,
        name: "keep-only",
        description: "Close every other window",
        keys: "Ctrl-W o",
    },
    Spec {
        command: Command::NextWindow,
        name: "next-window",
        description: "Focus the next window",
        keys: "Ctrl-W w",
    },
    Spec {
        command: Command::PreviousWindow,
        name: "previous-window",
        description: "Focus the previous window",
        keys: "Ctrl-W p",
    },
    Spec {
        command: Command::Equalize,
        name: "equalize",
        description: "Make every window the same size",
        keys: "Ctrl-W =",
    },
    Spec {
        command: Command::ScrollDown,
        name: "scroll-down",
        description: "Scroll down one line",
        keys: "j",
    },
    Spec {
        command: Command::ScrollUp,
        name: "scroll-up",
        description: "Scroll up one line",
        keys: "k",
    },
    Spec {
        command: Command::PageDown,
        name: "page-down",
        description: "Scroll down one page",
        keys: "PgDn",
    },
    Spec {
        command: Command::PageUp,
        name: "page-up",
        description: "Scroll up one page",
        keys: "PgUp",
    },
    Spec {
        command: Command::Top,
        name: "top",
        description: "Go to the top of the document",
        keys: "Home",
    },
    Spec {
        command: Command::Bottom,
        name: "bottom",
        description: "Go to the end of the document",
        keys: "End",
    },
    Spec {
        command: Command::ToggleWrap,
        name: "toggle-wrap",
        description: "Turn soft wrap on or off for this view",
        keys: "z",
    },
    Spec {
        command: Command::ToggleFrontmatter,
        name: "toggle-frontmatter",
        description: "Collapse or expand the frontmatter block",
        keys: "f",
    },
    Spec {
        command: Command::Outline,
        name: "outline",
        description: "Show the heading outline",
        keys: "o",
    },
    Spec {
        command: Command::FootnoteJump,
        name: "footnote-jump",
        description: "Jump between a footnote and its definition",
        keys: "F",
    },
    Spec {
        command: Command::ImagePath,
        name: "image-path",
        description: "Reveal the next image's path",
        keys: "M",
    },
    Spec {
        command: Command::NextHeading,
        name: "next-heading",
        description: "Jump to the next heading",
        keys: "]",
    },
    Spec {
        command: Command::PreviousHeading,
        name: "previous-heading",
        description: "Jump to the previous heading",
        keys: "[",
    },
    Spec {
        command: Command::Search,
        name: "search",
        description: "Search this file",
        keys: "/",
    },
    Spec {
        command: Command::Stats,
        name: "stats",
        description: "Reading statistics",
        keys: "S",
    },
    Spec {
        command: Command::Diagnostics,
        name: "diagnostics",
        description: "Problems in this document",
        keys: "D",
    },
    Spec {
        command: Command::Links,
        name: "links",
        description: "List this document's links",
        keys: "L",
    },
    Spec {
        command: Command::Replace,
        name: "replace",
        description: "Find and replace across open files",
        keys: "R",
    },
    Spec {
        command: Command::ToggleTask,
        name: "toggle-task",
        description: "Tick the first task checkbox in view",
        keys: "Space",
    },
    Spec {
        command: Command::Picker,
        name: "picker",
        description: "Fuzzy file picker",
        keys: "Ctrl-P",
    },
    Spec {
        command: Command::Browser,
        name: "browser",
        description: "File browser",
        keys: "Ctrl-B",
    },
    Spec {
        command: Command::CrossFileSearch,
        name: "cross-file-search",
        description: "Search every file in the tree",
        keys: "Ctrl-F",
    },
    Spec {
        command: Command::EnterEdit,
        name: "edit",
        description: "Edit the source",
        keys: "i",
    },
    Spec {
        command: Command::BackToReading,
        name: "read",
        description: "Back to the rendered view",
        keys: "Esc",
    },
    Spec {
        command: Command::Undo,
        name: "undo",
        description: "Undo the last edit",
        keys: "u",
    },
    Spec {
        command: Command::Redo,
        name: "redo",
        description: "Redo the last undone edit",
        keys: "Ctrl-R",
    },
    Spec {
        command: Command::YankLine,
        name: "yank-line",
        description: "Copy this line",
        keys: "yy",
    },
    Spec {
        command: Command::Paste,
        name: "paste",
        description: "Paste after the cursor",
        keys: "p",
    },
    Spec {
        command: Command::PasteBefore,
        name: "paste-before",
        description: "Paste before the cursor",
        keys: "P",
    },
    Spec {
        command: Command::CopySelection,
        name: "copy",
        description: "Copy the selection, or this line",
        keys: "Ctrl-C",
    },
    Spec {
        command: Command::ThemeDefault,
        name: "theme-default",
        description: "Use the dark theme",
        keys: "",
    },
    Spec {
        command: Command::ThemeLight,
        name: "theme-light",
        description: "Use the light theme",
        keys: "",
    },
    Spec {
        command: Command::ThemeMinimal,
        name: "theme-minimal",
        description: "Use no colour, only weight",
        keys: "",
    },
    Spec {
        command: Command::KeymapVim,
        name: "keymap-vim",
        description: "Use vim keys",
        keys: "",
    },
    Spec {
        command: Command::KeymapModeless,
        name: "keymap-modeless",
        description: "Use modeless keys",
        keys: "",
    },
    Spec {
        command: Command::SaveSession,
        name: "save-session",
        description: "Remember these files, windows and cursors",
        keys: "",
    },
    Spec {
        command: Command::ClearSession,
        name: "clear-session",
        description: "Forget the saved session",
        keys: "",
    },
];

impl Command {
    /// The table.
    pub fn table() -> &'static [Spec] {
        TABLE
    }

    /// The table entry for this command.
    pub fn spec(self) -> &'static Spec {
        TABLE
            .iter()
            .find(|spec| spec.command == self)
            .expect("every command has a table entry")
    }

    /// The name this command is invoked by.
    pub fn name(self) -> &'static str {
        self.spec().name
    }

    /// Every name a command can be invoked by, for validating the bindings in
    /// a config file before the key that uses one is ever pressed.
    pub fn names() -> Vec<&'static str> {
        TABLE.iter().map(|spec| spec.name).collect()
    }

    /// Resolve a name typed after `:` or matched in the palette.
    ///
    /// The single word form is the table's own, so `:save` and the palette's
    /// "save" are the same identifier. The two-word forms milestone 4 grew -
    /// `copy plain`, `copy ansi`, `copy source` - are still accepted, because
    /// they read better to type and are already in people's hands.
    pub fn parse(text: &str) -> Option<Command> {
        let text = text.trim();
        let direct = TABLE
            .iter()
            .find(|spec| spec.name == text)
            .map(|s| s.command);
        if direct.is_some() {
            return direct;
        }
        match text {
            "w" => Some(Command::Save),
            "wall" | "wa" => Some(Command::SaveAll),
            "q" => Some(Command::Quit),
            "q!" => Some(Command::QuitForce),
            "copy plain" => Some(Command::CopyPlain),
            "copy ansi" => Some(Command::CopyAnsi),
            "copy source" => Some(Command::CopySource),
            "export html" => Some(Command::ExportHtml),
            "export pdf" => Some(Command::ExportPdf),
            _ => None,
        }
    }

    /// Perform the command.
    pub fn run(self, app: &mut App) -> Outcome {
        match self {
            Command::Save => {
                app.save_active();
                Outcome::Done
            }
            Command::SaveAll => {
                app.save_all_modified();
                Outcome::Done
            }
            Command::Quit | Command::QuitForce => {
                app.request_quit(self == Command::QuitForce);
                Outcome::Quit
            }
            Command::CopyPlain => {
                app.copy_rendered_plain();
                Outcome::Done
            }
            Command::CopyAnsi => {
                app.copy_rendered_ansi();
                Outcome::Done
            }
            Command::CopySource => {
                app.copy_source();
                Outcome::Done
            }
            Command::ExportHtml => {
                app.export_html();
                Outcome::Done
            }
            Command::ExportPdf => {
                app.export_pdf();
                Outcome::Done
            }
            Command::NextView => {
                app.next_view();
                Outcome::Done
            }
            Command::PreviousView => {
                app.previous_view();
                Outcome::Done
            }
            Command::SplitBelow => {
                app.split(SplitMode::Split(Direction::Stacked));
                Outcome::Done
            }
            Command::SplitRight => {
                app.split(SplitMode::Split(Direction::SideBySide));
                Outcome::Done
            }
            Command::CloseWindow => {
                app.close_active();
                Outcome::Done
            }
            Command::KeepOnly => {
                app.keep_only();
                Outcome::Done
            }
            Command::NextWindow => {
                app.focus_window(1);
                Outcome::Done
            }
            Command::PreviousWindow => {
                app.focus_window(-1);
                Outcome::Done
            }
            Command::Equalize => {
                app.equalize();
                Outcome::Done
            }
            Command::ScrollDown => {
                app.scroll_down();
                Outcome::Done
            }
            Command::ScrollUp => {
                app.scroll_up();
                Outcome::Done
            }
            Command::PageDown => {
                app.scroll_down_by(app.view_height());
                Outcome::Done
            }
            Command::PageUp => {
                app.scroll_up_by(app.view_height());
                Outcome::Done
            }
            Command::Top => {
                app.scroll_to_top();
                Outcome::Done
            }
            Command::Bottom => {
                app.scroll_to_bottom();
                Outcome::Done
            }
            Command::ToggleWrap => {
                app.toggle_wrap();
                Outcome::Done
            }
            Command::ToggleFrontmatter => {
                app.toggle_frontmatter();
                Outcome::Done
            }
            Command::Outline => {
                app.open_outline();
                Outcome::Done
            }
            Command::FootnoteJump => {
                app.jump_footnote();
                Outcome::Done
            }
            Command::ImagePath => {
                app.reveal_image();
                Outcome::Done
            }
            Command::NextHeading => {
                app.step_heading(1);
                Outcome::Done
            }
            Command::PreviousHeading => {
                app.step_heading(-1);
                Outcome::Done
            }
            Command::Search => {
                app.open_search();
                Outcome::Done
            }
            Command::Stats => {
                app.open_stats();
                Outcome::Done
            }
            Command::Diagnostics => {
                app.open_diagnostics();
                Outcome::Done
            }
            Command::Links => {
                app.open_links();
                Outcome::Done
            }
            Command::Replace => {
                app.open_replace();
                Outcome::Done
            }
            Command::ToggleTask => {
                if app.toggle_visible_task() {
                    Outcome::Done
                } else {
                    Outcome::Unavailable
                }
            }
            Command::Picker => {
                app.open_picker();
                Outcome::Done
            }
            Command::Browser => {
                app.open_browser();
                Outcome::Done
            }
            Command::CrossFileSearch => {
                app.open_file_search();
                Outcome::Done
            }
            Command::EnterEdit => {
                app.set_mode(Mode::Insert);
                Outcome::Done
            }
            Command::BackToReading => {
                app.set_mode(Mode::Reading);
                Outcome::Done
            }
            Command::Undo => {
                if app.undo() {
                    Outcome::Done
                } else {
                    Outcome::Unavailable
                }
            }
            Command::Redo => {
                if app.redo() {
                    Outcome::Done
                } else {
                    Outcome::Unavailable
                }
            }
            Command::YankLine => {
                app.yank_line();
                Outcome::Done
            }
            Command::Paste => {
                app.paste_after(false);
                Outcome::Done
            }
            Command::PasteBefore => {
                app.paste_after(true);
                Outcome::Done
            }
            Command::CopySelection => {
                app.copy_selection();
                Outcome::Done
            }
            Command::ThemeDefault => {
                app.set_theme(crate::core::config::ThemeName::Default);
                Outcome::Done
            }
            Command::ThemeLight => {
                app.set_theme(crate::core::config::ThemeName::Light);
                Outcome::Done
            }
            Command::ThemeMinimal => {
                app.set_theme(crate::core::config::ThemeName::Minimal);
                Outcome::Done
            }
            Command::KeymapVim => {
                app.set_keymap(crate::core::config::Keymap::Vim);
                Outcome::Done
            }
            Command::KeymapModeless => {
                app.set_keymap(crate::core::config::Keymap::Modeless);
                Outcome::Done
            }
            Command::SaveSession => {
                // The whole screen, not the focused window: the session
                // records each window as a fraction of the screen, and
                // measuring against one pane's content rows would scale every
                // fraction by however far that pane fell short of it.
                app.save_session(app.screen_width, app.screen_height);
                Outcome::Done
            }
            Command::ClearSession => {
                app.clear_session();
                Outcome::Done
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Command, TABLE};
    use std::collections::HashSet;

    #[test]
    fn every_command_has_exactly_one_table_entry() {
        let mut seen = HashSet::new();
        for spec in TABLE {
            assert!(
                seen.insert(spec.command),
                "{:?} appears twice",
                spec.command
            );
            assert!(!spec.name.is_empty(), "{:?} has no name", spec.command);
            assert!(
                !spec.description.is_empty(),
                "{:?} has no description",
                spec.command
            );
        }
        // And no command is missing one.
        for command in ALL_COMMANDS {
            assert!(seen.contains(command), "{command:?} has no table entry");
        }
        assert_eq!(seen.len(), ALL_COMMANDS.len());
    }

    /// Every variant, kept beside the table so the two cannot drift.
    const ALL_COMMANDS: &[Command] = &[
        Command::Save,
        Command::SaveAll,
        Command::Quit,
        Command::QuitForce,
        Command::CopyPlain,
        Command::CopyAnsi,
        Command::CopySource,
        Command::ExportHtml,
        Command::ExportPdf,
        Command::NextView,
        Command::PreviousView,
        Command::SplitBelow,
        Command::SplitRight,
        Command::CloseWindow,
        Command::KeepOnly,
        Command::NextWindow,
        Command::PreviousWindow,
        Command::Equalize,
        Command::ScrollDown,
        Command::ScrollUp,
        Command::PageDown,
        Command::PageUp,
        Command::Top,
        Command::Bottom,
        Command::ToggleWrap,
        Command::ToggleFrontmatter,
        Command::Outline,
        Command::NextHeading,
        Command::PreviousHeading,
        Command::FootnoteJump,
        Command::ImagePath,
        Command::Search,
        Command::Stats,
        Command::Diagnostics,
        Command::Links,
        Command::Replace,
        Command::ToggleTask,
        Command::Picker,
        Command::Browser,
        Command::CrossFileSearch,
        Command::EnterEdit,
        Command::BackToReading,
        Command::Undo,
        Command::Redo,
        Command::YankLine,
        Command::Paste,
        Command::PasteBefore,
        Command::CopySelection,
        Command::ThemeDefault,
        Command::ThemeLight,
        Command::ThemeMinimal,
        Command::KeymapVim,
        Command::KeymapModeless,
        Command::SaveSession,
        Command::ClearSession,
    ];

    #[test]
    fn names_are_unique_and_round_trip() {
        let mut names = HashSet::new();
        for spec in TABLE {
            assert!(names.insert(spec.name), "duplicate name {}", spec.name);
            assert_eq!(
                Command::parse(spec.name),
                Some(spec.command),
                "{} does not resolve to itself",
                spec.name
            );
        }
    }

    #[test]
    fn the_milestone_four_aliases_still_work() {
        assert_eq!(Command::parse("w"), Some(Command::Save));
        assert_eq!(Command::parse("wall"), Some(Command::SaveAll));
        assert_eq!(Command::parse("q"), Some(Command::Quit));
        assert_eq!(Command::parse("q!"), Some(Command::QuitForce));
        assert_eq!(Command::parse("copy plain"), Some(Command::CopyPlain));
        assert_eq!(Command::parse("copy ansi"), Some(Command::CopyAnsi));
        assert_eq!(Command::parse("copy source"), Some(Command::CopySource));
        assert_eq!(Command::parse("export html"), Some(Command::ExportHtml));
        assert_eq!(Command::parse("export pdf"), Some(Command::ExportPdf));
        // Surrounding whitespace is the user's, not ours.
        assert_eq!(Command::parse("  save  "), Some(Command::Save));
    }

    #[test]
    fn an_unknown_command_does_not_resolve() {
        assert_eq!(Command::parse(""), None);
        assert_eq!(Command::parse("nonsense"), None);
        assert_eq!(Command::parse("save now"), None);
        assert_eq!(Command::parse("sve"), None);
    }

    #[test]
    fn a_command_name_that_looks_like_an_alias_is_still_the_table_name() {
        // "copy" is the palette's name for copying the selection; the
        // milestone 4 alias "copy plain" is a different command, and the two
        // do not collide.
        assert_eq!(Command::parse("copy"), Some(Command::CopySelection));
        assert_eq!(Command::parse("copy plain"), Some(Command::CopyPlain));
    }

    #[test]
    fn the_table_is_grouped_so_the_palette_reads_as_a_menu() {
        // The first entry is the one people reach for, and the file commands
        // come before the appearance ones.
        assert_eq!(TABLE[0].command, Command::Save);
        let last = TABLE.len() - 1;
        assert!(matches!(
            TABLE[last].command,
            Command::SaveSession | Command::ClearSession
        ));
    }
}

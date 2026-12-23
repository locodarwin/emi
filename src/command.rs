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
//! - Milestone 5 task 4's keymap remapping, which maps a key to a command.
//!
//! So a command's name is a real identifier, not a display string: it has to
//! be the same word in all three places.

use crate::app::{App, Mode, SplitMode};
use crate::window::{Direction, Side};

/// What running a command did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// It ran. The event loop carries on.
    Done,
    /// emi should leave.
    Quit,
    /// The command does not apply right now - nothing was opened, nothing
    /// changed, and says so rather than pretending.
    Unavailable,
}

/// Every action emi can be asked to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    // -- file --
    New,
    Save,
    SaveAs,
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
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    ResizeLeft,
    ResizeRight,
    ResizeUp,
    ResizeDown,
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
    Links,
    Replace,
    ToggleTask,
    // -- files --
    Picker,
    Browser,
    CrossFileSearch,
    Help,
    // -- editing --
    EnterEdit,
    BackToReading,
    Undo,
    Redo,
    Paste,
    CopySelection,
    Cut,
    SelectAll,
    DeleteLine,
    FindNext,
    FindPrevious,
    // -- appearance --
    ThemeDefault,
    ThemeLight,
    ThemeMinimal,
    /// The next theme round: default, light, minimal, default again.
    ThemeNext,
    /// The menu bar, opened at its first menu.
    Menu,
    SaveSession,
    ClearSession,
}

/// One row of the command table: the command, the name it is invoked by, a
/// sentence describing it, and the key that already reaches it, if any.
pub struct Spec {
    pub command: Command,
    pub name: &'static str,
    pub description: &'static str,
    /// The keys that reach this command today, for the help and the manual.
    pub keys: &'static str,
}

/// The table, in the order the help and the manual list it.
///
/// Grouped by what the action is about rather than alphabetised, so the
/// list reads as a menu.
pub const TABLE: &[Spec] = &[
    Spec {
        command: Command::Save,
        name: "save",
        description: "Write this file",
        keys: "Ctrl-S",
    },
    Spec {
        command: Command::SaveAs,
        name: "save-as",
        description: "Write this file under another name",
        keys: "F12",
    },
    Spec {
        command: Command::New,
        name: "new",
        description: "Start an empty file",
        keys: "Ctrl-N",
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
        keys: "Ctrl-Q",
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
        keys: "Ctrl-C",
    },
    Spec {
        command: Command::CopyAnsi,
        name: "copy-ansi",
        description: "Copy the rendered view with color",
        keys: "",
    },
    Spec {
        command: Command::CopySource,
        name: "copy-source",
        description: "Copy the raw source",
        keys: "Alt-C",
    },
    Spec {
        command: Command::ExportHtml,
        name: "export-html",
        description: "Write this file as standalone HTML",
        keys: "F7",
    },
    Spec {
        command: Command::ExportPdf,
        name: "export-pdf",
        description: "Write this file as a PDF, through a converter",
        keys: "F8",
    },
    Spec {
        command: Command::NextView,
        name: "next-view",
        description: "Focus the next view",
        keys: "Ctrl-PgDn",
    },
    Spec {
        command: Command::PreviousView,
        name: "previous-view",
        description: "Focus the previous view",
        keys: "Ctrl-PgUp",
    },
    Spec {
        command: Command::SplitBelow,
        name: "split-below",
        description: "Split the window below",
        keys: "Alt-S",
    },
    Spec {
        command: Command::SplitRight,
        name: "split-right",
        description: "Split the window to the right",
        keys: "Alt-R",
    },
    Spec {
        command: Command::CloseWindow,
        name: "close-window",
        description: "Close the focused window",
        keys: "Ctrl-W",
    },
    Spec {
        command: Command::KeepOnly,
        name: "keep-only",
        description: "Close every other window",
        keys: "Alt-O",
    },
    Spec {
        command: Command::FocusLeft,
        name: "focus-left",
        description: "Go to the window on the left",
        keys: "Ctrl-Left",
    },
    Spec {
        command: Command::FocusRight,
        name: "focus-right",
        description: "Go to the window on the right",
        keys: "Ctrl-Right",
    },
    Spec {
        command: Command::FocusUp,
        name: "focus-up",
        description: "Go to the window above",
        keys: "Alt-Up",
    },
    Spec {
        command: Command::FocusDown,
        name: "focus-down",
        description: "Go to the window below",
        keys: "Alt-Down",
    },
    Spec {
        command: Command::ResizeLeft,
        name: "resize-left",
        description: "Move the window's edge left",
        keys: "Alt-Shift-Left",
    },
    Spec {
        command: Command::ResizeRight,
        name: "resize-right",
        description: "Move the window's edge right",
        keys: "Alt-Shift-Right",
    },
    Spec {
        command: Command::ResizeUp,
        name: "resize-up",
        description: "Move the window's edge up",
        keys: "Alt-Shift-Up",
    },
    Spec {
        command: Command::ResizeDown,
        name: "resize-down",
        description: "Move the window's edge down",
        keys: "Alt-Shift-Down",
    },
    Spec {
        command: Command::Equalize,
        name: "equalize",
        description: "Make every window the same size",
        keys: "Alt-0",
    },
    Spec {
        command: Command::ScrollDown,
        name: "scroll-down",
        description: "Scroll down one line",
        keys: "Down",
    },
    Spec {
        command: Command::ScrollUp,
        name: "scroll-up",
        description: "Scroll up one line",
        keys: "Up",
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
        keys: "Alt-Z",
    },
    Spec {
        command: Command::ToggleFrontmatter,
        name: "toggle-frontmatter",
        description: "Collapse or expand the frontmatter block",
        keys: "Alt-M",
    },
    Spec {
        command: Command::Outline,
        name: "outline",
        description: "Show the heading outline",
        keys: "Ctrl-T",
    },
    Spec {
        command: Command::FootnoteJump,
        name: "footnote-jump",
        description: "Jump between a footnote and its definition",
        keys: "Alt-J",
    },
    Spec {
        command: Command::ImagePath,
        name: "image-path",
        description: "Reveal the next image's path",
        keys: "Alt-I",
    },
    Spec {
        command: Command::NextHeading,
        name: "next-heading",
        description: "Jump to the next heading",
        keys: "Ctrl-Down",
    },
    Spec {
        command: Command::PreviousHeading,
        name: "previous-heading",
        description: "Jump to the previous heading",
        keys: "Ctrl-Up",
    },
    Spec {
        command: Command::Search,
        name: "search",
        description: "Search this file",
        keys: "Ctrl-F",
    },
    Spec {
        command: Command::FindNext,
        name: "find-next",
        description: "The next match of the last search",
        keys: "F3",
    },
    Spec {
        command: Command::FindPrevious,
        name: "find-previous",
        description: "The previous match of the last search",
        keys: "Shift-F3",
    },
    Spec {
        command: Command::Stats,
        name: "stats",
        description: "Reading statistics",
        keys: "F4",
    },
    Spec {
        command: Command::Links,
        name: "links",
        description: "List this document's links",
        keys: "Ctrl-L",
    },
    Spec {
        command: Command::Replace,
        name: "replace",
        description: "Find and replace across open files",
        keys: "Ctrl-R",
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
        description: "Open a file by typing part of its name",
        keys: "Ctrl-O",
    },
    Spec {
        command: Command::Browser,
        name: "browser",
        description: "Open a file by walking the folders",
        keys: "Alt-B",
    },
    Spec {
        command: Command::CrossFileSearch,
        name: "cross-file-search",
        description: "Search every file in the tree",
        keys: "Ctrl-G",
    },
    Spec {
        command: Command::Help,
        name: "help",
        description: "Every key, on screen",
        keys: "Ctrl-?",
    },
    Spec {
        command: Command::EnterEdit,
        name: "edit",
        description: "Edit the source",
        keys: "Enter",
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
        keys: "Ctrl-Z",
    },
    Spec {
        command: Command::Redo,
        name: "redo",
        description: "Redo the last undone edit",
        keys: "Ctrl-Y",
    },
    Spec {
        command: Command::Paste,
        name: "paste",
        description: "Paste after the cursor",
        keys: "Ctrl-V",
    },
    Spec {
        command: Command::CopySelection,
        name: "copy",
        description: "Copy the selection, or this line",
        keys: "Ctrl-C",
    },
    Spec {
        command: Command::Cut,
        name: "cut",
        description: "Cut the selection, or this line",
        keys: "Ctrl-X",
    },
    Spec {
        command: Command::SelectAll,
        name: "select-all",
        description: "Select the whole file",
        keys: "Ctrl-A",
    },
    Spec {
        command: Command::DeleteLine,
        name: "delete-line",
        description: "Delete this line",
        keys: "Ctrl-K",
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
        description: "Use no color, only weight",
        keys: "",
    },
    Spec {
        command: Command::Menu,
        name: "menu",
        description: "The menus",
        keys: "F10",
    },
    Spec {
        command: Command::ThemeNext,
        name: "theme-next",
        description: "The next theme: default, light, minimal, round again",
        keys: "Alt-T",
    },
    Spec {
        command: Command::SaveSession,
        name: "save-session",
        description: "Remember these files, windows and cursors",
        keys: "F9",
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

    /// Resolve a name typed after `:`.
    ///
    /// The single word form is the table's own, so `:save` and the help's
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
            Command::SaveAs => {
                app.open_save_as();
                Outcome::Done
            }
            Command::New => {
                app.new_file();
                Outcome::Done
            }
            Command::SaveAll => {
                app.save_all_modified();
                Outcome::Done
            }
            Command::Quit | Command::QuitForce => {
                // `request_quit` raises the prompt and says no when there
                // are unsaved changes; quitting anyway would lose them.
                if app.request_quit(self == Command::QuitForce) {
                    Outcome::Quit
                } else {
                    Outcome::Done
                }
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
                // The last window closing is a quit, and the loop has to
                // hear it: dropped here, `:close-window` and the Window
                // menu left the loop drawing a workspace with no views.
                if app.close_active() {
                    Outcome::Quit
                } else {
                    Outcome::Done
                }
            }
            Command::KeepOnly => {
                app.keep_only();
                Outcome::Done
            }
            Command::FocusLeft => {
                app.focus_toward(Side::Left);
                Outcome::Done
            }
            Command::FocusRight => {
                app.focus_toward(Side::Right);
                Outcome::Done
            }
            Command::FocusUp => {
                app.focus_toward(Side::Up);
                Outcome::Done
            }
            Command::FocusDown => {
                app.focus_toward(Side::Down);
                Outcome::Done
            }
            Command::ResizeLeft => {
                app.resize_window(Side::Left);
                Outcome::Done
            }
            Command::ResizeRight => {
                app.resize_window(Side::Right);
                Outcome::Done
            }
            Command::ResizeUp => {
                app.resize_window(Side::Up);
                Outcome::Done
            }
            Command::ResizeDown => {
                app.resize_window(Side::Down);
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
                app.toggle_outline();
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
            Command::Help => {
                app.open_help();
                Outcome::Done
            }
            Command::EnterEdit => {
                app.set_mode(Mode::Edit);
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
            Command::Paste => {
                app.paste();
                Outcome::Done
            }
            Command::CopySelection => {
                app.copy_selection();
                Outcome::Done
            }
            Command::Cut => {
                app.cut_selection();
                Outcome::Done
            }
            Command::SelectAll => {
                app.select_all();
                Outcome::Done
            }
            Command::DeleteLine => {
                app.delete_line();
                Outcome::Done
            }
            Command::FindNext => {
                app.find_next(1);
                Outcome::Done
            }
            Command::FindPrevious => {
                app.find_next(-1);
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
            Command::Menu => {
                app.open_menu(0);
                Outcome::Done
            }
            Command::ThemeNext => {
                use crate::core::config::ThemeName;
                app.set_theme(match app.config.theme {
                    ThemeName::Default => ThemeName::Light,
                    ThemeName::Light => ThemeName::Minimal,
                    ThemeName::Minimal => ThemeName::Default,
                });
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
        Command::New,
        Command::Save,
        Command::SaveAs,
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
        Command::FocusLeft,
        Command::FocusRight,
        Command::FocusUp,
        Command::FocusDown,
        Command::ResizeLeft,
        Command::ResizeRight,
        Command::ResizeUp,
        Command::ResizeDown,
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
        Command::FindNext,
        Command::FindPrevious,
        Command::Stats,
        Command::Links,
        Command::Replace,
        Command::ToggleTask,
        Command::Picker,
        Command::Browser,
        Command::CrossFileSearch,
        Command::Help,
        Command::EnterEdit,
        Command::BackToReading,
        Command::Undo,
        Command::Redo,
        Command::Paste,
        Command::CopySelection,
        Command::Cut,
        Command::SelectAll,
        Command::DeleteLine,
        Command::ThemeDefault,
        Command::ThemeLight,
        Command::ThemeMinimal,
        Command::Menu,
        Command::ThemeNext,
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
        // "copy" is the table's name for copying the selection; the
        // milestone 4 alias "copy plain" is a different command, and the two
        // do not collide.
        assert_eq!(Command::parse("copy"), Some(Command::CopySelection));
        assert_eq!(Command::parse("copy plain"), Some(Command::CopyPlain));
    }

    #[test]
    fn the_table_is_grouped_so_the_help_reads_as_a_menu() {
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

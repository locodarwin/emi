//! The Files panel: what its keys, its menu and the mouse do.
//!
//! The tree and everything done to the disk are `core::tree`'s. This is the
//! part that knows about the open files, which have to follow one that is
//! renamed or moved and give up their windows for one that is deleted.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use unicode_segmentation::UnicodeSegmentation;

use super::{App, Buffer, Mode, View, free_name, global_chord};
use crate::core::config;
use crate::core::line::Line;
use crate::core::model::Role;
use crate::core::tree::{self, Kind, Tree};
use crate::ui::{self, FileName, FileRow, MenuRow, Theme};
use crate::window::Direction;

/// Which part of the screen has the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Focus {
    /// The focused window.
    #[default]
    Document,
    Panel(Panel),
}

/// The panels beside the windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Files,
    Headings,
}

/// The Files panel's state.
#[derive(Debug, Clone)]
pub struct Files {
    pub tree: Tree,
    /// The first row on show.
    pub scroll: usize,
    /// The name being typed, for a new file or folder or a new name.
    pub naming: Option<Naming>,
    pub menu: Option<FileMenu>,
    /// What was cut or copied.
    pub clip: Option<Clip>,
    /// The question about a file on its way out.
    pub deleting: Option<Deleting>,
    /// The file the tree was last opened out to.
    revealed: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Naming {
    pub what: NamingWhat,
    pub line: Line,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NamingWhat {
    /// The selected file or folder.
    Rename,
    /// Something new in the selected folder.
    File,
    Folder,
}

/// The menu on a file: the selected row, and the cell it was opened at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileMenu {
    pub selection: usize,
    pub at: (u16, u16),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub path: PathBuf,
    /// Whether pasting takes it from where it is.
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deleting {
    pub path: PathBuf,
    /// The trash would not have it, and this asks about doing without.
    pub forever: bool,
    pub question: String,
}

/// What can be done to a file or a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open,
    OpenRight,
    OpenBelow,
    NewFile,
    NewFolder,
    Rename,
    Cut,
    Copy,
    Paste,
    Delete,
}

/// The narrowest screen with a panel, and with both.
const PANEL_MIN: u16 = 20;
const BOTH_MIN: u16 = 90;

type Row = Option<(Action, &'static str, &'static str)>;

const FILE_MENU: &[Row] = &[
    Some((Action::Open, "Open", "Enter")),
    Some((Action::OpenRight, "Open to the right", "Alt-R")),
    Some((Action::OpenBelow, "Open below", "Alt-S")),
    None,
    Some((Action::NewFile, "New file…", "Ctrl-N")),
    Some((Action::NewFolder, "New folder…", "Alt-N")),
    None,
    Some((Action::Rename, "Rename…", "F2")),
    Some((Action::Cut, "Cut", "Ctrl-X")),
    Some((Action::Copy, "Copy", "Ctrl-C")),
    Some((Action::Paste, "Paste", "Ctrl-V")),
    None,
    Some((Action::Delete, "Delete…", "Del")),
];

const FOLDER_MENU: &[Row] = &[
    Some((Action::Open, "Open or close", "Enter")),
    None,
    Some((Action::NewFile, "New file…", "Ctrl-N")),
    Some((Action::NewFolder, "New folder…", "Alt-N")),
    None,
    Some((Action::Rename, "Rename…", "F2")),
    Some((Action::Cut, "Cut", "Ctrl-X")),
    Some((Action::Copy, "Copy", "Ctrl-C")),
    Some((Action::Paste, "Paste", "Ctrl-V")),
    None,
    Some((Action::Delete, "Delete…", "Del")),
];

const ROOT_MENU: &[Row] = &[
    Some((Action::NewFile, "New file…", "Ctrl-N")),
    Some((Action::NewFolder, "New folder…", "Alt-N")),
    None,
    Some((Action::Paste, "Paste", "Ctrl-V")),
];

impl Files {
    pub fn new(root: &Path) -> Files {
        Files {
            tree: Tree::new(root),
            scroll: 0,
            naming: None,
            menu: None,
            clip: None,
            deleting: None,
            revealed: None,
        }
    }

    fn menu_items(&self) -> &'static [Row] {
        match self.tree.selected().kind {
            Kind::Root => ROOT_MENU,
            Kind::Folder { .. } => FOLDER_MENU,
            Kind::Markdown | Kind::Other => FILE_MENU,
        }
    }

    pub fn menu_rows(&self) -> Vec<MenuRow> {
        self.menu_items()
            .iter()
            .map(|row| match row {
                Some((_, label, keys)) => MenuRow::Item {
                    label,
                    keys,
                    check: None,
                },
                None => MenuRow::Rule,
            })
            .collect()
    }

    /// Move the open menu's highlight to the next item, over the lines.
    pub fn menu_step(&mut self, forward: bool, wrap: bool) {
        let items = self.menu_items();
        let Some(menu) = &mut self.menu else {
            return;
        };
        let mut at = menu.selection;
        loop {
            at = match (forward, at) {
                (true, at) if at + 1 == items.len() && !wrap => return,
                (false, 0) if !wrap => return,
                (true, at) => (at + 1) % items.len(),
                (false, at) => (at + items.len() - 1) % items.len(),
            };
            if items[at].is_some() {
                menu.selection = at;
                return;
            }
        }
    }

    /// The row the name being typed takes: the file's own, or the one below
    /// the folder it is going in.
    fn naming_row(&self) -> Option<usize> {
        let naming = self.naming.as_ref()?;
        let below = usize::from(naming.what != NamingWhat::Rename);
        Some(self.tree.selection() + below)
    }

    /// The entry drawn `row` rows into the list, which a new name being
    /// typed pushes down. The name itself is none.
    pub(super) fn entry_at(&self, row: usize) -> Option<usize> {
        let row = row + self.scroll;
        match self.naming_row() {
            Some(name) if row == name => None,
            Some(name) if row > name && self.row_count() > self.tree.nodes().len() => Some(row - 1),
            _ => Some(row),
        }
    }

    pub fn row_count(&self) -> usize {
        let new = self
            .naming
            .as_ref()
            .is_some_and(|naming| naming.what != NamingWhat::Rename);
        self.tree.nodes().len() + usize::from(new)
    }

    /// Scroll just as far as keeps the row being worked on in view.
    fn keep_in_view(&mut self, height: usize) {
        let row = self.naming_row().unwrap_or(self.tree.selection());
        let height = height.max(1);
        self.scroll = self
            .scroll
            .min(row)
            .max((row + 1).saturating_sub(height))
            .min(self.row_count().saturating_sub(height));
    }

    /// Every row for the painter. `unsaved` says whether a file is open with
    /// changes.
    fn rows(&self, unsaved: impl Fn(&Path) -> bool) -> Vec<FileRow<'_>> {
        let cut = self.clip.as_ref().filter(|clip| clip.cut);
        let mut rows: Vec<FileRow> = self
            .tree
            .nodes()
            .iter()
            .map(|node| FileRow {
                depth: node.depth,
                mark: match node.kind {
                    Kind::Folder { open: true } => "▾",
                    Kind::Folder { open: false } => "▸",
                    _ => "",
                },
                name: FileName::Is(&node.name),
                role: match node.kind {
                    _ if cut.is_some_and(|clip| clip.path == node.path) => Role::BrowserOther,
                    Kind::Root => Role::BrowserTitle,
                    Kind::Folder { .. } => Role::BrowserDir,
                    Kind::Markdown => Role::BrowserFile,
                    Kind::Other => Role::BrowserOther,
                },
                unsaved: unsaved(&node.path),
            })
            .collect();
        if let (Some(naming), Some(at)) = (&self.naming, self.naming_row()) {
            let name = FileName::Typed(&naming.line);
            if naming.what == NamingWhat::Rename {
                rows[at].name = name;
                rows[at].unsaved = false;
            } else {
                let depth = self.child_depth();
                let folder = naming.what == NamingWhat::Folder;
                rows.insert(
                    at,
                    FileRow {
                        depth,
                        mark: if folder { "▸" } else { "" },
                        name,
                        role: if folder {
                            Role::BrowserDir
                        } else {
                            Role::BrowserFile
                        },
                        unsaved: false,
                    },
                );
            }
        }
        rows
    }

    /// How deep what is in the selected folder sits.
    fn child_depth(&self) -> usize {
        let node = self.tree.selected();
        node.depth + usize::from(node.kind != Kind::Root)
    }
}

impl App {
    /// The panels that are open, on the side each is on: left, then right.
    pub(super) fn open_panels(&self) -> [Option<Panel>; 2] {
        // A screen with no room for one has none.
        let room = self.screen_width >= PANEL_MIN;
        self.sides(self.files_open && room, self.outline_open && room)
    }

    /// The ones a screen this wide shows: both where they leave the document
    /// half of it, the last one used where they would not.
    pub(super) fn panels_shown(&self, width: u16) -> [Option<Panel>; 2] {
        let room = width >= PANEL_MIN;
        let both = width >= BOTH_MIN;
        let shown =
            |panel, open, other: bool| open && room && (both || !other || self.front == panel);
        self.sides(
            shown(Panel::Files, self.files_open, self.outline_open),
            shown(Panel::Headings, self.outline_open, self.files_open),
        )
    }

    fn sides(&self, files: bool, headings: bool) -> [Option<Panel>; 2] {
        let files = files.then_some(Panel::Files);
        let headings = headings.then_some(Panel::Headings);
        if self.swapped {
            [headings, files]
        } else {
            [files, headings]
        }
    }

    fn panel_shown(&self, panel: Panel) -> bool {
        self.panels_shown(self.screen_width).contains(&Some(panel))
    }

    pub(super) fn is_focused(&self, panel: Panel) -> bool {
        self.focus == Focus::Panel(panel)
    }

    /// Give a panel the keys.
    pub(super) fn focus_panel(&mut self, panel: Panel) {
        self.focus = Focus::Panel(panel);
        self.front = panel;
        if panel == Panel::Headings
            && let Some(current) = self.current_heading()
        {
            self.outline_selection = current;
        }
    }

    /// The Files panel, its tree read the first time it is wanted.
    pub(super) fn files_mut(&mut self) -> &mut Files {
        let root = &self.root;
        self.files.get_or_insert_with(|| Files::new(root))
    }

    /// Show the Files panel and give it the keys, or hide it.
    pub fn toggle_files(&mut self) {
        if self.panel_shown(Panel::Files) {
            self.hide_panel(Panel::Files);
        } else {
            self.files_open = true;
            self.follow_window();
            self.focus_panel(Panel::Files);
        }
    }

    /// Show or hide the Headings panel.
    pub fn toggle_outline(&mut self) {
        if self.panel_shown(Panel::Headings) {
            self.hide_panel(Panel::Headings);
        } else {
            self.outline_open = true;
            self.front = Panel::Headings;
        }
    }

    fn hide_panel(&mut self, panel: Panel) {
        match panel {
            Panel::Files => {
                self.files_open = false;
                if let Some(files) = &mut self.files {
                    files.naming = None;
                    files.menu = None;
                }
            }
            Panel::Headings => self.outline_open = false,
        }
        // Where only one fits, hiding it is for the room: the other one,
        // which was behind it, does not take its place.
        if self.screen_width < BOTH_MIN {
            (self.files_open, self.outline_open) = (false, false);
        }
        if self.is_focused(panel) {
            self.focus = Focus::Document;
        }
    }

    /// Trade the panels' sides, and remember it.
    pub fn swap_panels(&mut self) {
        self.swapped = !self.swapped;
        let side = |right| if right { "right" } else { "left" };
        let mut on = Vec::new();
        if self.files_open || !self.outline_open {
            on.push(format!("Files on the {}", side(self.swapped)));
        }
        if self.outline_open || !self.files_open {
            on.push(format!("Headings on the {}", side(!self.swapped)));
        }
        self.status_message = Some(on.join(", "));
        if let Some(path) = &self.state_file {
            let state = config::State {
                swapped: self.swapped,
            };
            if let Err(err) = config::save_state(&state, path) {
                self.status_message = Some(format!("cannot remember that: {err}"));
            }
        }
    }

    /// Get the Files panel ready to be painted with `height` rows: read what
    /// changed on disk, and while the keys are elsewhere follow the file in
    /// the focused window.
    pub(super) fn sync_files(&mut self, height: usize) {
        let focused = self.is_focused(Panel::Files);
        let files = self.files_mut();
        if files.naming.is_none() {
            files.tree.refresh_if_changed();
        }
        let followed = !focused && self.follow_window();
        let files = self.files_mut();
        if focused || followed {
            files.keep_in_view(height);
        }
        let most = files.row_count().saturating_sub(height.max(1));
        files.scroll = files.scroll.min(most);
    }

    /// Select the file in the focused window, if that is another one than
    /// the last time. Returns whether it was.
    fn follow_window(&mut self) -> bool {
        let current = self.current_file();
        let files = self.files_mut();
        if files.revealed == current {
            return false;
        }
        if let Some(path) = &current {
            files.tree.reveal(path);
        }
        files.revealed = current;
        true
    }

    /// The file in the focused window, if it is one on disk.
    fn current_file(&self) -> Option<PathBuf> {
        let buffer = self.active_buffer();
        (buffer.named && !buffer.fresh).then(|| buffer.key.clone())
    }

    pub(super) fn paint_files(&self, theme: &Theme, area: Rect, buf: &mut ratatui::buffer::Buffer) {
        let Some(files) = &self.files else {
            return;
        };
        let changed: Vec<&PathBuf> = self
            .buffers
            .iter()
            .filter(|buffer| buffer.modified && buffer.named)
            .map(|buffer| &buffer.key)
            .collect();
        let rows = files.rows(|path| changed.iter().any(|key| *key == path));
        let focused = self.is_focused(Panel::Files);
        // The bar is on the panel's own row while it has the keys, and on
        // the document's file while that does.
        let selection = if focused {
            Some(files.naming_row().unwrap_or(files.tree.selection()))
        } else {
            self.current_file()
                .and_then(|path| files.tree.row_of(&path))
        };
        ui::paint_files(
            theme,
            area,
            &rows,
            selection,
            files.scroll,
            focused,
            buf,
            None,
        );
    }

    /// The status bar's word and hints while a panel has the keys.
    pub(super) fn panel_status(&self) -> Option<(&'static str, &'static str)> {
        match self.focus {
            Focus::Panel(Panel::Files) => {}
            Focus::Panel(Panel::Headings) => {
                return Some(("HEADINGS", "Enter go there   Esc back"));
            }
            Focus::Document => return None,
        }
        let files = self.files.as_ref()?;
        let node = files.tree.selected();
        Some(match files.naming.as_ref().map(|naming| naming.what) {
            Some(NamingWhat::Rename) => ("RENAME", "Enter rename   Esc cancel"),
            Some(NamingWhat::File) => ("NEW FILE", "Enter create   Esc cancel"),
            Some(NamingWhat::Folder) => ("NEW FOLDER", "Enter create   Esc cancel"),
            None if node.kind == Kind::Root => ("FILES", "Ctrl-N new   Left up a folder"),
            None => ("FILES", "Enter open   F2 rename   Del delete   Ctrl-N new"),
        })
    }

    /// The selected file as the status bar names it: from the panel's root.
    pub(super) fn selected_file_name(&self) -> String {
        let Some(files) = &self.files else {
            return String::new();
        };
        let node = files.tree.selected();
        match node.path.strip_prefix(files.tree.root()) {
            Ok(inside) if !inside.as_os_str().is_empty() => inside.display().to_string(),
            _ => node.name.clone(),
        }
    }

    /// Open the selected file: in the focused window, or in one of its own
    /// beside it. A folder opens or closes.
    fn open_selected_file(&mut self, split: Option<Direction>) {
        let files = self.files_mut();
        if files.tree.selected().is_folder() {
            files.tree.toggle();
            return;
        }
        let path = files.tree.selected().path.clone();
        self.open_file(&path, split);
    }

    fn open_file(&mut self, path: &Path, split: Option<Direction>) {
        let width = self.active_view().pane_width();
        let opened = match split {
            None => self.open_path(path, width).map(|_| ()),
            Some(direction) => self.open_path_split(path, direction),
        };
        match opened {
            Ok(()) => self.focus = Focus::Document,
            Err(why) => self.status_message = Some(why),
        }
    }

    pub(super) fn file_action(&mut self, action: Action) {
        self.files_mut().menu = None;
        match action {
            Action::Open => self.open_selected_file(None),
            Action::OpenRight => self.open_selected_file(Some(Direction::SideBySide)),
            Action::OpenBelow => self.open_selected_file(Some(Direction::Stacked)),
            Action::NewFile => self.name_new(NamingWhat::File),
            Action::NewFolder => self.name_new(NamingWhat::Folder),
            Action::Rename => {
                let files = self.files_mut();
                if files.tree.selected().kind == Kind::Root {
                    return;
                }
                let node = files.tree.selected();
                let mut line = Line::new(node.name.clone());
                // Before the extension, which is seldom what changes.
                if !node.is_folder()
                    && let Some(extension) = node.path.extension()
                {
                    for _ in 0..=extension.to_string_lossy().graphemes(true).count() {
                        line.left();
                    }
                }
                files.naming = Some(Naming {
                    what: NamingWhat::Rename,
                    line,
                });
            }
            Action::Cut | Action::Copy => {
                let files = self.files_mut();
                let node = files.tree.selected();
                if node.kind == Kind::Root {
                    return;
                }
                let cut = action == Action::Cut;
                let does = if cut { "moves" } else { "copies" };
                let message = format!("Ctrl-V {does} {} to the folder you pick", node.name);
                files.clip = Some(Clip {
                    path: node.path.clone(),
                    cut,
                });
                self.status_message = Some(message);
            }
            Action::Paste => self.paste_file(),
            Action::Delete => self.ask_delete(),
        }
    }

    /// Start typing a name for something new in the selected folder, or in
    /// the one the selected file is in.
    fn name_new(&mut self, what: NamingWhat) {
        let files = self.files_mut();
        let folder = files.tree.target();
        if let Some(row) = files.tree.row_of(&folder) {
            files.tree.select(row);
        }
        files.tree.open_selected();
        files.naming = Some(Naming {
            what,
            line: Line::default(),
        });
    }

    /// `Enter` on a typed name. What cannot be done says why and leaves the
    /// name there to change.
    fn finish_naming(&mut self) {
        let files = self.files_mut();
        let Some(naming) = &files.naming else {
            return;
        };
        let what = naming.what;
        let name = naming.line.text().to_string();
        let selected = files.tree.selected().path.clone();
        let to = match what {
            NamingWhat::Rename => selected.with_file_name(name.trim()),
            NamingWhat::File => selected.join(tree::new_file_name(&name)),
            NamingWhat::Folder => selected.join(name.trim()),
        };
        let done = self.not_waited_for(&to).and_then(|()| match what {
            NamingWhat::Rename => self.follow(&selected, |path| tree::rename(path, &name)),
            NamingWhat::File => tree::create_file(&selected, &name),
            NamingWhat::Folder => tree::create_folder(&selected, &name),
        });
        let path = match done {
            Ok(path) => path,
            Err(why) => {
                self.status_message = Some(why);
                return;
            }
        };
        let files = self.files_mut();
        files.naming = None;
        files.tree.refresh();
        files.tree.reveal(&path);
        if what == NamingWhat::File {
            self.open_file(&path, None);
            if self.focus == Focus::Document {
                self.set_mode(Mode::Edit);
            }
        }
    }

    fn paste_file(&mut self) {
        let files = self.files_mut();
        let Some(clip) = files.clip.clone() else {
            self.status_message = Some("nothing to paste: Ctrl-X or Ctrl-C a file first".into());
            return;
        };
        let folder = files.tree.target();
        let to = if clip.cut {
            Ok(folder.join(clip.path.file_name().unwrap_or_default()))
        } else {
            tree::copy_name(&clip.path, &folder)
        };
        let done = to.and_then(|to| self.not_waited_for(&to)).and_then(|()| {
            if clip.cut {
                self.follow(&clip.path, |path| tree::move_into(path, &folder))
            } else {
                tree::copy_into(&clip.path, &folder)
            }
        });
        match done {
            Ok(path) => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let did = if clip.cut { "moved" } else { "copied" };
                self.status_message = Some(format!("{did} {name}"));
                let files = self.files_mut();
                if clip.cut {
                    files.clip = None;
                }
                files.tree.refresh();
                files.tree.reveal(&path);
            }
            Err(why) => self.status_message = Some(why),
        }
    }

    /// Refuse a name that is free on the disk but is an open file's, which
    /// saving it will want: two files would share it, and one be lost.
    fn not_waited_for(&self, path: &Path) -> Result<(), String> {
        let key = super::file_key(path);
        if !tree::taken(path) && self.buffers.iter().any(|b| b.key.starts_with(&key)) {
            let name = path.file_name().unwrap_or_default().display();
            return Err(format!("{name} is open here and not saved yet"));
        }
        Ok(())
    }

    /// See that every open file is still saved where it was read from. One
    /// opened through a link that moved or went is saved by its own name.
    fn settle_paths(&mut self) {
        for buffer in self.buffers.iter_mut().filter(|b| b.named && !b.fresh) {
            if std::fs::canonicalize(&buffer.path).ok().as_ref() != Some(&buffer.key) {
                buffer.path = buffer.key.clone();
                buffer.stale = true;
            }
        }
    }

    /// Move `from` with `how`, and take the open files along: a buffer on it
    /// or in it goes on being that file, under its new name.
    fn follow(
        &mut self,
        from: &Path,
        how: impl FnOnce(&Path) -> Result<PathBuf, String>,
    ) -> Result<PathBuf, String> {
        let link = std::fs::symlink_metadata(from).is_ok_and(|meta| meta.is_symlink());
        let real = std::fs::canonicalize(from).unwrap_or_else(|_| from.to_path_buf());
        let to = how(from)?;
        let real_to = std::fs::canonicalize(&to).unwrap_or_else(|_| to.clone());
        for buffer in &mut self.buffers {
            // Links and pictures are looked for from the file's folder, and
            // one file may show another.
            buffer.stale = true;
            // A link that moved is still a link to the same file.
            if link {
                if let Some(path) = tree::rebase(&buffer.path, from, &to) {
                    buffer.path = path;
                }
                continue;
            }
            if let Some(key) = tree::rebase(&buffer.key, &real, &real_to) {
                buffer.path = key.clone();
                buffer.key = key;
            } else if let Some(path) = tree::rebase(&buffer.path, &real, &real_to) {
                buffer.path = path;
            }
            if let Some(root) = tree::rebase(&buffer.root, &real, &real_to) {
                buffer.root = root;
            }
        }
        self.settle_paths();
        if let Some(root) = tree::rebase(&self.root, &real, &real_to) {
            self.root = root;
        }
        let files = self.files_mut();
        files.tree.moved(from, &to);
        if let Some(revealed) = &mut files.revealed
            && let Some(path) = tree::rebase(revealed, &real, &real_to)
        {
            *revealed = path;
        }
        if let Some(clip) = &mut files.clip
            && let Some(path) = tree::rebase(&clip.path, from, &to)
        {
            clip.path = path;
        }
        Ok(to)
    }

    fn ask_delete(&mut self) {
        let node = self.files_mut().tree.selected().clone();
        if node.kind == Kind::Root {
            return;
        }
        let real = std::fs::canonicalize(&node.path).unwrap_or_else(|_| node.path.clone());
        let unsaved = self
            .buffers
            .iter()
            .any(|buffer| buffer.modified && buffer.named && buffer.key.starts_with(&real));
        let link = std::fs::symlink_metadata(&node.path).is_ok_and(|meta| meta.is_symlink());
        let unsaved = unsaved && !link;
        let what = if link {
            format!("the link {}", node.name)
        } else if node.is_folder() {
            match tree::count_files(&node.path, 1000) {
                0 => format!("the empty folder {}", node.name),
                1 => format!("the folder {} and the file in it", node.name),
                1000 => format!("the folder {} and its 1000 or more files", node.name),
                n => format!("the folder {} and its {n} files", node.name),
            }
        } else {
            node.name.clone()
        };
        let note = if unsaved {
            ", with changes not saved"
        } else {
            ""
        };
        self.files_mut().deleting = Some(Deleting {
            path: node.path,
            forever: false,
            question: format!("Move {what} to the trash{note}? (y/n)"),
        });
    }

    /// `y` to the question. The file goes to the trash; if the trash cannot
    /// take it, that is another question.
    pub(super) fn delete_confirmed(&mut self) {
        let Some(deleting) = self.files_mut().deleting.take() else {
            return;
        };
        let path = deleting.path;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let link = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_symlink());
        let real = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let done = if deleting.forever {
            tree::delete(&path)
        } else {
            match &self.trash {
                Some(trash) => tree::trash(&path, trash),
                None => Err(std::io::Error::other("this system has none")),
            }
        };
        match done {
            Ok(()) => {
                let gone = if deleting.forever {
                    format!("deleted {name}")
                } else {
                    format!("moved {name} to the trash")
                };
                if !link {
                    self.close_deleted(&real);
                }
                self.settle_paths();
                self.status_message = Some(gone);
            }
            Err(err) if deleting.forever => {
                self.status_message = Some(format!("cannot delete {name}: {err}"));
            }
            Err(err) => {
                let question = format!("No trash for {name} ({err}). Delete it for good? (y/n)");
                self.files_mut().deleting = Some(Deleting {
                    question,
                    path,
                    forever: true,
                });
                return;
            }
        }
        let files = self.files_mut();
        if files
            .clip
            .as_ref()
            .is_some_and(|clip| clip.path.starts_with(&path))
        {
            files.clip = None;
        }
        files.tree.refresh();
    }

    /// Close the windows on what was at `path`. One with changes that were
    /// never saved stays: its text is nowhere else, and saving it puts the
    /// file back, unless something else has the name by then.
    fn close_deleted(&mut self, path: &Path) {
        for buffer in &mut self.buffers {
            if buffer.named && buffer.modified && buffer.key.starts_with(path) {
                buffer.path = buffer.key.clone();
                buffer.fresh = true;
                buffer.saved.clear();
            }
        }
        while let Some(view) = self.views.iter().position(|view| {
            let buffer = &self.buffers[view.buffer];
            buffer.named && !buffer.modified && buffer.key.starts_with(path)
        }) {
            if self.views.len() == 1 {
                self.start_over();
                return;
            }
            self.drop_view(view);
        }
        for buffer in &mut self.buffers {
            buffer.sync_modified();
        }
    }

    /// Take a view away, and its window with it unless that is the last one,
    /// which shows another view instead.
    fn drop_view(&mut self, view: usize) {
        self.drag = None;
        let was_on = self.active;
        let buffer = self.views[view].buffer;
        self.tree.remove_leaf(view);
        self.views.remove(view);
        let after = |index: usize| index - usize::from(index > view);
        if self.tree.leaves_len() == 1 && self.tree.contains(view) {
            self.active = view.min(self.views.len() - 1);
            self.tree = crate::window::Window::new(self.active);
        } else {
            self.tree.shift_down(view);
            self.active = after(was_on);
            if was_on == view {
                let mut leaves = Vec::new();
                self.tree.leaves(&mut leaves);
                self.active = leaves[0];
            }
        }
        if !self.views.iter().any(|view| view.buffer == buffer) {
            self.remove_buffer(buffer);
        }
    }

    /// Put a new file in the one view there is, in place of what it showed.
    fn start_over(&mut self) {
        let path = free_name(&self.root, &self.buffers);
        self.buffers = vec![Buffer::unnamed(path, &self.root)];
        let width = self.active_view().pane_width();
        let view: View = self.new_view(0, width);
        self.views = vec![view];
        self.active = 0;
        self.drag = None;
        let focus = self.focus;
        self.set_mode(Mode::Edit);
        self.focus = focus;
    }

    /// The question about a file on its way out, if one is waiting.
    pub(super) fn delete_question(&self) -> Option<&str> {
        let deleting = self.files.as_ref()?.deleting.as_ref()?;
        Some(&deleting.question)
    }

    pub(super) fn naming_file(&self) -> bool {
        self.files.as_ref().is_some_and(|f| f.naming.is_some())
    }

    pub(super) fn file_menu(&self) -> Option<FileMenu> {
        self.files.as_ref()?.menu
    }

    /// Open the menu on the selected row, at a cell of the screen.
    pub(super) fn open_file_menu(&mut self, at: (u16, u16)) {
        self.files_mut().menu = Some(FileMenu { selection: 0, at });
    }

    /// A press in the Files panel, on an entry of its list, or `None` on
    /// its title or its edge.
    pub(super) fn click_files(&mut self, index: Option<usize>, menu_at: Option<(u16, u16)>) {
        self.focus = Focus::Panel(Panel::Files);
        let files = self.files_mut();
        match index.filter(|index| *index < files.tree.nodes().len()) {
            Some(index) => files.tree.select(index),
            // Below the last one is the folder they are all in.
            None if menu_at.is_some() => files.tree.select(0),
            None => return,
        }
        match menu_at {
            Some(at) => self.open_file_menu(at),
            None => self.open_selected_file(None),
        }
    }

    pub(super) fn scroll_files(&mut self, down: bool, by: usize, area: Rect) {
        let height = crate::ui::pane_inner(area).height as usize;
        let files = self.files_mut();
        let most = files.row_count().saturating_sub(height);
        files.scroll = if down {
            (files.scroll + by).min(most)
        } else {
            files.scroll.saturating_sub(by)
        };
        // The keys pick up from what is on show.
        let last = files.scroll + height.max(1) - 1;
        let selection = files.tree.selection().clamp(files.scroll, last);
        files.tree.select(selection);
    }
}

/// Keys while the Files panel has them. A letter goes to the next name that
/// starts with it; what does something to a file is a chord or a named key.
pub(super) fn dispatch_files(app: &mut App, key: KeyCode, modifiers: KeyModifiers) -> bool {
    let ctrl = modifiers.contains(KeyModifiers::CONTROL);
    let alt = modifiers.contains(KeyModifiers::ALT);
    let shift = modifiers.contains(KeyModifiers::SHIFT);
    let page = app.view_height.max(2) as isize - 1;
    let action = match key {
        KeyCode::Enter if !ctrl && !alt => Action::Open,
        KeyCode::Char('r') if alt => Action::OpenRight,
        KeyCode::Char('s') if alt => Action::OpenBelow,
        KeyCode::Char('n') if ctrl => Action::NewFile,
        KeyCode::Char('n') if alt => Action::NewFolder,
        KeyCode::F(2) => Action::Rename,
        KeyCode::Char('x') if ctrl => Action::Cut,
        KeyCode::Char('c') if ctrl => Action::Copy,
        KeyCode::Char('v') if ctrl => Action::Paste,
        KeyCode::Delete => Action::Delete,
        _ if ctrl || alt => return global_chord(app, key, modifiers),
        _ => {
            match key {
                KeyCode::Esc => app.focus = Focus::Document,
                KeyCode::Tab => app.step_window(1),
                KeyCode::BackTab => app.step_window(-1),
                KeyCode::Menu => app.menu_on_selection(),
                KeyCode::F(10) if shift => app.menu_on_selection(),
                _ => {
                    let tree = &mut app.files_mut().tree;
                    match key {
                        KeyCode::Down => tree.step(1),
                        KeyCode::Up => tree.step(-1),
                        KeyCode::PageDown => tree.step(page),
                        KeyCode::PageUp => tree.step(-page),
                        KeyCode::Home => tree.select(0),
                        KeyCode::End => tree.select(usize::MAX),
                        KeyCode::Right => tree.right(),
                        KeyCode::Left | KeyCode::Backspace => tree.left(),
                        KeyCode::Char(letter) => tree.seek(letter),
                        _ => return global_chord(app, key, modifiers),
                    }
                }
            }
            return false;
        }
    };
    app.file_action(action);
    false
}

/// Keys while a name is being typed in the panel.
pub(super) fn dispatch_naming(app: &mut App, key: KeyCode, modifiers: KeyModifiers) {
    let chord = modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    let files = app.files_mut();
    let Some(naming) = &mut files.naming else {
        return;
    };
    let line = &mut naming.line;
    match key {
        KeyCode::Enter => app.finish_naming(),
        KeyCode::Esc => files.naming = None,
        KeyCode::Left => line.left(),
        KeyCode::Right => line.right(),
        KeyCode::Home => line.home(),
        KeyCode::End => line.end(),
        KeyCode::Backspace => line.backspace(),
        KeyCode::Delete => line.delete(),
        KeyCode::Char(ch) if !chord => line.insert(ch),
        _ => {}
    }
}

/// Keys while the menu on a file is open.
pub(super) fn dispatch_file_menu(app: &mut App, key: KeyCode) {
    let files = app.files_mut();
    let Some(menu) = files.menu else {
        return;
    };
    match key {
        KeyCode::Down => files.menu_step(true, true),
        KeyCode::Up => files.menu_step(false, true),
        KeyCode::Enter => app.run_file_menu(menu.selection),
        KeyCode::Esc | KeyCode::Menu | KeyCode::F(10) => files.menu = None,
        _ => {}
    }
}

impl App {
    /// Open the menu at the selected row's name.
    fn menu_on_selection(&mut self) {
        let Some(area) = self.areas(self.screen_width, self.screen_height).files else {
            return;
        };
        let inner = ui::pane_inner(area);
        let files = self.files_mut();
        let row = files.tree.selection().saturating_sub(files.scroll) as u16;
        self.open_file_menu((inner.x + 6, inner.y + row));
    }

    /// Do what row `row` of the open menu says; a line between two does
    /// nothing, and leaves the menu there.
    pub(super) fn run_file_menu(&mut self, row: usize) {
        let files = self.files_mut();
        if let Some(Some((action, _, _))) = files.menu_items().get(row) {
            self.file_action(*action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Config;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const NONE: KeyModifiers = KeyModifiers::NONE;
    const CTRL: KeyModifiers = KeyModifiers::CONTROL;
    const ALT: KeyModifiers = KeyModifiers::ALT;

    /// An app on the first of `files`, in a folder of its own holding them
    /// all, with the keys in the Files panel. Its trash is in there too.
    fn app(files: &[&str]) -> (App, PathBuf) {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("emi-panel-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(&path, format!("# {file}\n")).expect("write");
        }
        let root = std::fs::canonicalize(root).expect("root");
        let mut app = App::open(&root.join(files[0])).expect("open");
        (app.screen_width, app.screen_height) = (120, 30);
        app.trash = Some(root.join(".trash"));
        app.files_open = true;
        app.sync_files(20);
        app.focus_panel(Panel::Files);
        (app, root)
    }

    fn press(app: &mut App, key: KeyCode, modifiers: KeyModifiers) {
        app.status_message = None;
        assert!(!super::super::dispatch(app, key, modifiers, 20));
        app.sync_files(20);
    }

    fn typed(app: &mut App, text: &str) {
        for ch in text.chars() {
            press(app, KeyCode::Char(ch), NONE);
        }
    }

    fn select(app: &mut App, root: &Path, name: &str) {
        assert!(app.files_mut().tree.reveal(&root.join(name)), "{name}");
    }

    fn at(app: &mut App) -> String {
        app.files_mut().tree.selected().name.clone()
    }

    #[test]
    fn emi_starts_with_the_panel_hidden_until_it_is_asked_for() {
        let (_, root) = app(&["a.md"]);
        let mut app = App::open(&root.join("a.md")).expect("open");
        (app.screen_width, app.screen_height) = (120, 30);
        assert_eq!(app.panels_shown(120), [None, Some(Panel::Headings)]);
        // It is no stop on the way round, either.
        press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
        assert!(app.is_focused(Panel::Headings));
        press(&mut app, KeyCode::Esc, NONE);
        // Nothing has painted it yet, and it opens on the file all the same.
        app.files = None;
        press(&mut app, KeyCode::Char('b'), ALT);
        assert!(app.is_focused(Panel::Files));
        assert_eq!(at(&mut app), "a.md");
        let both = [Some(Panel::Files), Some(Panel::Headings)];
        assert_eq!(app.panels_shown(120), both);
        let config = Config {
            files: true,
            ..Config::default()
        };
        let mut app = App::open_with(&root.join("a.md"), config).expect("open");
        app.screen_width = 120;
        assert_eq!(app.panels_shown(120), both);
        assert_eq!(app.focus, Focus::Document);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_panel_starts_on_the_open_file_and_follows_the_window() {
        let (mut app, root) = app(&["a.md", "in/b.md"]);
        assert_eq!(at(&mut app), "a.md");
        select(&mut app, &root, "in/b.md");
        press(&mut app, KeyCode::Enter, NONE);
        assert_eq!(app.focus, Focus::Document);
        assert!(app.active_buffer().path.ends_with("in/b.md"));
        app.previous_view();
        app.sync_files(20);
        assert_eq!(at(&mut app), "a.md");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn shift_tab_goes_document_files_headings_and_round() {
        let (mut app, root) = app(&["a.md"]);
        press(&mut app, KeyCode::Esc, NONE);
        let files = Focus::Panel(Panel::Files);
        let headings = Focus::Panel(Panel::Headings);
        for want in [files, headings, Focus::Document] {
            press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
            assert_eq!(app.focus, want);
        }
        // Swapped, the panel on the left is still the first one back.
        press(&mut app, KeyCode::Char('p'), ALT);
        assert!(
            app.status_message
                .as_deref()
                .is_some_and(|m| m.contains("Files on the right"))
        );
        for want in [headings, files, Focus::Document] {
            press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
            assert_eq!(app.focus, want);
        }
        for want in [files, headings, Focus::Document] {
            press(&mut app, KeyCode::Tab, NONE);
            assert_eq!(app.focus, want);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn swapping_moves_the_panels_and_is_remembered() {
        let (mut app, root) = app(&["a.md"]);
        let path = root.join("state/emi/state.toml");
        app.state_file = Some(path.clone());
        let before = app.areas(120, 30);
        assert!(before.files.unwrap().x < before.headings.unwrap().x);
        press(&mut app, KeyCode::Char('p'), ALT);
        let after = app.areas(120, 30);
        assert_eq!(after.files, before.headings);
        assert_eq!(after.headings, before.files);
        assert!(config::load_state(&path).swapped);
        // One on its own moves to the other side.
        app.outline_open = false;
        assert!(app.areas(120, 30).files.unwrap().x > 0);
        press(&mut app, KeyCode::Char('p'), ALT);
        assert_eq!(app.areas(120, 30).files.unwrap().x, 0);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_narrow_screen_shows_the_panel_last_used() {
        let (mut app, root) = app(&["a.md"]);
        app.screen_width = 80;
        let shown = |app: &App| {
            let areas = app.areas(80, 24);
            (areas.files.is_some(), areas.headings.is_some())
        };
        assert_eq!(shown(&app), (true, false));
        press(&mut app, KeyCode::BackTab, KeyModifiers::SHIFT);
        assert_eq!(app.focus, Focus::Panel(Panel::Headings));
        assert_eq!(shown(&app), (false, true));
        // Its key brings the other one out from behind.
        press(&mut app, KeyCode::Char('b'), ALT);
        assert_eq!(app.focus, Focus::Panel(Panel::Files));
        assert_eq!(shown(&app), (true, false));
        // Hidden, it does not leave the other in its place.
        press(&mut app, KeyCode::Char('b'), ALT);
        assert_eq!(shown(&app), (false, false));
        press(&mut app, KeyCode::Char('t'), CTRL);
        assert_eq!(shown(&app), (false, true));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_new_file_goes_in_the_selected_folder_and_opens_to_type_in() {
        let (mut app, root) = app(&["a.md", "in/b.md"]);
        select(&mut app, &root, "in");
        press(&mut app, KeyCode::Char('n'), CTRL);
        assert_eq!(app.panel_status().map(|s| s.0), Some("NEW FILE"));
        typed(&mut app, "q new");
        assert!(!root.join("in/q new.md").exists());
        press(&mut app, KeyCode::Enter, NONE);
        assert!(root.join("in/q new.md").exists());
        assert_eq!(app.active_buffer().key, root.join("in/q new.md"));
        assert!(app.is_editing() && app.focus == Focus::Document);
        // A folder, and a name that is taken keeps the box.
        app.focus_panel(Panel::Files);
        select(&mut app, &root, "a.md");
        press(&mut app, KeyCode::Char('n'), ALT);
        typed(&mut app, "in");
        press(&mut app, KeyCode::Enter, NONE);
        assert!(app.naming_file() && app.status_message.is_some());
        typed(&mut app, "2");
        press(&mut app, KeyCode::Enter, NONE);
        assert!(root.join("in2").is_dir());
        assert_eq!(at(&mut app), "in2");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_renamed_file_stays_open_with_its_changes_and_saves_to_the_new_name() {
        let (mut app, root) = app(&["a.md", "b.md"]);
        app.buffers[0].text.push_str("more\n");
        app.buffers[0].sync_modified();
        press(&mut app, KeyCode::F(2), NONE);
        // The cursor is before `.md`.
        press(&mut app, KeyCode::Backspace, NONE);
        typed(&mut app, "plan");
        press(&mut app, KeyCode::Enter, NONE);
        assert!(root.join("plan.md").exists() && !root.join("a.md").exists());
        assert_eq!(at(&mut app), "plan.md");
        assert!(app.buffers[0].modified);
        assert!(app.save_active());
        let text = std::fs::read_to_string(root.join("plan.md")).expect("read");
        assert_eq!(text, "# a.md\nmore\n");
        assert!(!root.join("a.md").exists());
        // One that is taken is refused, and Esc leaves it be.
        press(&mut app, KeyCode::F(2), NONE);
        for _ in 0..4 {
            press(&mut app, KeyCode::Backspace, NONE);
        }
        typed(&mut app, "b");
        press(&mut app, KeyCode::Enter, NONE);
        assert!(app.naming_file());
        press(&mut app, KeyCode::Esc, NONE);
        assert!(!app.naming_file() && root.join("plan.md").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn renaming_a_folder_takes_the_open_files_in_it_along() {
        let (mut app, root) = app(&["in/a.md", "b.md"]);
        // The panel is on the folder the file is in; go up to see it.
        press(&mut app, KeyCode::Home, NONE);
        press(&mut app, KeyCode::Left, NONE);
        assert_eq!(at(&mut app), "in");
        press(&mut app, KeyCode::F(2), NONE);
        typed(&mut app, "side");
        press(&mut app, KeyCode::Enter, NONE);
        assert_eq!(app.active_buffer().key, root.join("inside/a.md"));
        assert_eq!(app.root, root.join("inside"));
        assert!(app.save_active());
        assert!(!root.join("in").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cut_and_copy_paste_into_the_folder_picked() {
        let (mut app, root) = app(&["a.md", "b.md", "in/c.md"]);
        select(&mut app, &root, "b.md");
        press(&mut app, KeyCode::Char('c'), CTRL);
        select(&mut app, &root, "in/c.md");
        press(&mut app, KeyCode::Char('v'), CTRL);
        assert!(root.join("in/b.md").exists() && root.join("b.md").exists());
        assert_eq!(at(&mut app), "b.md");
        select(&mut app, &root, "a.md");
        press(&mut app, KeyCode::Char('x'), CTRL);
        assert!(
            root.join("a.md").exists(),
            "nothing moves until it is pasted"
        );
        select(&mut app, &root, "in");
        press(&mut app, KeyCode::Char('v'), CTRL);
        assert!(root.join("in/a.md").exists() && !root.join("a.md").exists());
        assert_eq!(app.buffers[0].key, root.join("in/a.md"));
        // It moved once; there is nothing left to paste.
        press(&mut app, KeyCode::Char('v'), CTRL);
        assert!(
            app.status_message
                .as_deref()
                .is_some_and(|m| m.starts_with("nothing"))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn delete_asks_then_moves_to_the_trash_and_closes_the_window() {
        let (mut app, root) = app(&["a.md", "b.md", "c.md"]);
        for name in ["b.md", "c.md"] {
            app.open_path(&root.join(name), 40).expect("open");
        }
        app.focus_panel(Panel::Files);
        select(&mut app, &root, "b.md");
        press(&mut app, KeyCode::Delete, NONE);
        assert!(app.delete_question().is_some_and(|q| q.contains("b.md")));
        press(&mut app, KeyCode::Char('x'), NONE);
        press(&mut app, KeyCode::Enter, NONE);
        assert!(app.delete_question().is_some(), "only y or n answers");
        press(&mut app, KeyCode::Esc, NONE);
        assert!(root.join("b.md").exists() && app.delete_question().is_none());
        press(&mut app, KeyCode::Delete, NONE);
        press(&mut app, KeyCode::Char('y'), NONE);
        assert!(!root.join("b.md").exists());
        assert!(root.join(".trash/files/b.md").exists());
        assert_eq!(app.views.len(), 2);
        assert!(app.active_buffer().path.ends_with("c.md"), "still in front");
        // The one in the window, and then the last there is.
        for name in ["c.md", "a.md"] {
            select(&mut app, &root, name);
            press(&mut app, KeyCode::Delete, NONE);
            press(&mut app, KeyCode::Char('y'), NONE);
        }
        assert_eq!(app.views.len(), 1);
        assert!(!app.active_buffer().named && app.active_buffer().text.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn deleting_a_file_with_unsaved_changes_says_so_and_keeps_its_text() {
        let (mut app, root) = app(&["a.md", "b.md"]);
        app.buffers[0].text.push_str("more\n");
        app.buffers[0].sync_modified();
        press(&mut app, KeyCode::Delete, NONE);
        assert!(
            app.delete_question()
                .is_some_and(|q| q.contains("not saved"))
        );
        press(&mut app, KeyCode::Char('y'), NONE);
        assert!(!root.join("a.md").exists());
        assert_eq!(app.active_buffer().text, "# a.md\nmore\n");
        assert!(app.save_active());
        assert!(root.join("a.md").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn with_no_trash_it_asks_again_before_deleting_for_good() {
        let (mut app, root) = app(&["a.md", "b.md"]);
        app.trash = None;
        select(&mut app, &root, "b.md");
        press(&mut app, KeyCode::Delete, NONE);
        press(&mut app, KeyCode::Char('y'), NONE);
        assert!(root.join("b.md").exists());
        assert!(
            app.delete_question()
                .is_some_and(|q| q.contains("for good"))
        );
        press(&mut app, KeyCode::Char('n'), NONE);
        assert!(root.join("b.md").exists());
        press(&mut app, KeyCode::Delete, NONE);
        press(&mut app, KeyCode::Char('y'), NONE);
        press(&mut app, KeyCode::Char('y'), NONE);
        assert!(!root.join("b.md").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn deleting_a_file_in_one_of_two_windows_leaves_the_other() {
        let (mut app, root) = app(&["a.md", "b.md"]);
        select(&mut app, &root, "b.md");
        press(&mut app, KeyCode::Char('r'), ALT);
        assert_eq!(app.tree.leaves_len(), 2);
        app.focus_panel(Panel::Files);
        select(&mut app, &root, "a.md");
        press(&mut app, KeyCode::Delete, NONE);
        press(&mut app, KeyCode::Char('y'), NONE);
        assert_eq!((app.tree.leaves_len(), app.views.len()), (1, 1));
        assert!(app.tree.contains(app.active));
        assert!(app.active_buffer().path.ends_with("b.md"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_picture_says_it_is_not_text() {
        let (mut app, root) = app(&["a.md"]);
        std::fs::write(root.join("p.png"), b"\x89PNG\r\n\0\0").expect("write");
        app.files_mut().tree.refresh();
        select(&mut app, &root, "p.png");
        press(&mut app, KeyCode::Enter, NONE);
        assert_eq!(
            app.status_message.as_deref(),
            Some("p.png is not a text file")
        );
        assert!(app.is_focused(Panel::Files) && app.views.len() == 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_menu_opens_on_what_was_clicked_and_does_what_it_says() {
        let (mut app, root) = app(&["a.md", "in/b.md"]);
        // Rows: the root, `in`, a.md.
        app.click_files(Some(2), Some((5, 5)));
        assert_eq!(at(&mut app), "a.md");
        assert_eq!(app.files_mut().menu_rows().len(), FILE_MENU.len());
        // Up from the top goes round to Delete, over no line.
        press(&mut app, KeyCode::Up, NONE);
        press(&mut app, KeyCode::Enter, NONE);
        assert!(app.delete_question().is_some() && app.file_menu().is_none());
        press(&mut app, KeyCode::Char('n'), NONE);
        // Two items and a line down is New file.
        press(&mut app, KeyCode::F(10), KeyModifiers::SHIFT);
        for _ in 0..3 {
            press(&mut app, KeyCode::Down, NONE);
        }
        press(&mut app, KeyCode::Enter, NONE);
        assert_eq!(app.panel_status().map(|s| s.0), Some("NEW FILE"));
        press(&mut app, KeyCode::Esc, NONE);
        // Below the last row is the root's menu.
        app.click_files(Some(15), Some((5, 20)));
        assert_eq!(app.files_mut().menu_rows().len(), ROOT_MENU.len());
        press(&mut app, KeyCode::Esc, NONE);
        // A plain click opens a folder and keeps the keys, and opens a file.
        app.click_files(Some(1), None);
        assert_eq!(app.files_mut().tree.nodes().len(), 4);
        assert!(app.is_focused(Panel::Files));
        app.click_files(Some(2), None);
        assert!(app.active_buffer().path.ends_with("in/b.md"));
        assert_eq!(app.focus, Focus::Document);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn every_menu_ends_and_starts_on_something_to_do() {
        for menu in [FILE_MENU, FOLDER_MENU, ROOT_MENU] {
            assert!(menu[0].is_some() && menu[menu.len() - 1].is_some());
        }
    }

    #[test]
    fn a_long_tree_scrolls_to_keep_the_selection_in_view() {
        let names: Vec<String> = (10..60).map(|n| format!("{n}.md")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (mut app, root) = app(&names);
        press(&mut app, KeyCode::End, NONE);
        assert_eq!(app.files_mut().scroll, 51 - 20);
        press(&mut app, KeyCode::Home, NONE);
        assert_eq!(app.files_mut().scroll, 0);
        app.scroll_files(true, 3, Rect::new(0, 0, 30, 22));
        app.sync_files(20);
        assert_eq!(app.files_mut().scroll, 3, "the wheel is not fought");
        let _ = std::fs::remove_dir_all(root);
    }

    // -- nothing typed is lost, and nothing on disk is written over ---------

    fn read(root: &Path, name: &str) -> String {
        std::fs::read_to_string(root.join(name)).unwrap_or_default()
    }

    fn said(app: &App, what: &str) -> bool {
        app.status_message
            .as_deref()
            .is_some_and(|m| m.contains(what))
    }

    /// Edit the file in the window: `x` at its start.
    fn edit(app: &mut App) {
        app.set_mode(Mode::Edit);
        press(app, KeyCode::Home, CTRL);
        typed(app, "x");
    }

    fn rename_to(app: &mut App, name: &str) {
        press(app, KeyCode::F(2), NONE);
        press(app, KeyCode::End, NONE);
        for _ in 0..40 {
            press(app, KeyCode::Backspace, NONE);
        }
        typed(app, name);
        press(app, KeyCode::Enter, NONE);
    }

    #[test]
    fn a_started_file_never_replaces_one_that_turned_up() {
        let (_, root) = app(&["a.md"]);
        let plan = root.join("plan.md");
        let mut app = App::open(&plan).expect("start");
        typed(&mut app, "mine");
        std::fs::write(&plan, "theirs").expect("write");
        press(&mut app, KeyCode::Char('s'), CTRL);
        assert!(said(&app, "is there now"));
        // Save As offers the same name, and asks.
        press(&mut app, KeyCode::F(12), NONE);
        press(&mut app, KeyCode::Enter, NONE);
        assert!(app.save_as.as_ref().is_some_and(|s| s.replacing.is_some()));
        assert_eq!(read(&root, "plan.md"), "theirs");
        press(&mut app, KeyCode::Esc, NONE);
        press(&mut app, KeyCode::Esc, NONE);
        // Opening it says the two differ and keeps what was typed.
        app.open_path(&plan, 40).expect("open");
        assert!(said(&app, "not the one on disk"));
        assert_eq!(app.active_buffer().text, "mine");
        // With nothing typed there is only the one on disk to show.
        let mut app = App::open(&root.join("new.md")).expect("start");
        std::fs::write(root.join("new.md"), "on disk").expect("write");
        app.open_path(&root.join("new.md"), 40).expect("open");
        assert_eq!(app.active_buffer().text, "on disk");
        assert!(!app.active_buffer().fresh && app.views.len() == 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn one_started_file_is_one_however_it_is_spelled() {
        let (_, root) = app(&["in/a.md"]);
        std::fs::write(root.join("in/a.md"), "[p](plan.md)\n").expect("write");
        let paths = ["in/a.md", "in/plan.md", "in/../in/plan.md"].map(|name| root.join(name));
        let mut app = App::open_many(&paths).expect("open");
        assert_eq!((app.buffers.len(), app.views.len()), (2, 2));
        typed(&mut app, "typed");
        // A link to it shows it, and makes no empty file in its way.
        app.select_view(0);
        app.follow_target("plan.md", super::super::SplitMode::SameView);
        assert!(app.confirm_create.is_none());
        assert_eq!(app.active_buffer().text, "typed");
        assert!(app.save_active());
        assert_eq!(read(&root, "in/plan.md"), "typed");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_deleted_files_unsaved_text_and_its_name_are_kept_apart() {
        let (mut app, root) = app(&["a.md", "b.md", "in/a.md"]);
        edit(&mut app);
        app.focus_panel(Panel::Files);
        press(&mut app, KeyCode::Delete, NONE);
        press(&mut app, KeyCode::Char('y'), NONE);
        // The name is spoken for: nothing else takes it from the panel.
        select(&mut app, &root, "b.md");
        rename_to(&mut app, "a.md");
        assert!(said(&app, "open here and not saved"));
        press(&mut app, KeyCode::Esc, NONE);
        press(&mut app, KeyCode::Char('n'), CTRL);
        typed(&mut app, "a");
        press(&mut app, KeyCode::Enter, NONE);
        assert!(said(&app, "open here and not saved"));
        press(&mut app, KeyCode::Esc, NONE);
        for cut in ['x', 'c'] {
            select(&mut app, &root, "in/a.md");
            press(&mut app, KeyCode::Char(cut), CTRL);
            select(&mut app, &root, "b.md");
            press(&mut app, KeyCode::Char('v'), CTRL);
            assert!(said(&app, "open here and not saved"));
        }
        assert!(!root.join("a.md").exists() && root.join("b.md").exists());
        // Undone to what the file held, it is still nowhere but here.
        app.focus = Focus::Document;
        press(&mut app, KeyCode::Char('z'), CTRL);
        assert_eq!(app.active_buffer().text, "# a.md\n");
        assert!(app.any_modified());
        // Something outside takes the name, and is not written over.
        std::fs::write(root.join("a.md"), "theirs").expect("write");
        assert!(!app.save_active());
        assert_eq!(read(&root, "a.md"), "theirs");
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_opened_through_a_link_is_saved_where_it_really_is() {
        use std::os::unix::fs::symlink;
        // Moved to where its name is another file's, renamed, and deleted.
        for how in ["move", "rename", "delete"] {
            let (_, root) = app(&["real.md", "sub/real.md"]);
            symlink("real.md", root.join("link.md")).expect("link");
            // Spelled as the tree does not, which a relative path is too.
            let mut app = App::open(&root.join("sub/../link.md")).expect("open");
            app.trash = Some(root.join(".trash"));
            app.sync_files(20);
            app.focus_panel(Panel::Files);
            select(&mut app, &root, "link.md");
            match how {
                "move" => {
                    press(&mut app, KeyCode::Char('x'), CTRL);
                    select(&mut app, &root, "sub");
                    press(&mut app, KeyCode::Char('v'), CTRL);
                }
                "rename" => rename_to(&mut app, "other.md"),
                _ => {
                    press(&mut app, KeyCode::Delete, NONE);
                    assert!(
                        app.delete_question()
                            .is_some_and(|q| q.contains("the link"))
                    );
                    press(&mut app, KeyCode::Char('y'), NONE);
                }
            }
            assert!(!tree::taken(&root.join("link.md")), "{how}");
            edit(&mut app);
            assert!(app.save_active());
            assert_eq!(read(&root, "real.md"), "x# real.md\n", "{how}");
            assert_eq!(read(&root, "sub/real.md"), "# sub/real.md\n", "{how}");
            assert!(!tree::taken(&root.join("link.md")), "{how}");
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn replacing_in_a_started_file_is_an_edit() {
        let (_, root) = app(&["a.md"]);
        let mut app = App::open(&root.join("plan.md")).expect("start");
        typed(&mut app, "foo");
        std::fs::write(root.join("plan.md"), "theirs").expect("write");
        press(&mut app, KeyCode::Char('r'), CTRL);
        typed(&mut app, "foo");
        press(&mut app, KeyCode::Tab, NONE);
        typed(&mut app, "bar");
        press(&mut app, KeyCode::Enter, NONE);
        press(&mut app, KeyCode::Enter, NONE);
        press(&mut app, KeyCode::Char('y'), NONE);
        assert_eq!(app.active_buffer().text, "bar");
        assert!(app.any_modified());
        assert_eq!(read(&root, "plan.md"), "theirs");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn closing_the_other_windows_keeps_unsaved_files() {
        let (mut app, root) = app(&["a.md", "b.md", "c.md"]);
        edit(&mut app);
        for name in ["b.md", "c.md"] {
            app.open_path(&root.join(name), 40).expect("open");
        }
        press(&mut app, KeyCode::Char('o'), ALT);
        assert!(said(&app, "a.md stays open"));
        assert_eq!(app.tab_names(), ["c.md", "a.md"]);
        assert!(app.any_modified() && app.buffers.len() == 2);
        app.select_view(1);
        assert_eq!(app.active_buffer().text, "x# a.md\n");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_saved_session_names_whole_paths() {
        let (_, root) = app(&["a.md"]);
        let relative = Path::new("README.md");
        let app = App::open(relative).expect("open");
        let session = app.capture_session(100, 30);
        assert!(session.files[0].is_absolute());
        let _ = std::fs::remove_dir_all(root);
    }

    // -- the keys go where the eye is ----------------------------------------

    #[test]
    fn a_file_opened_another_way_takes_the_keys() {
        use super::super::{Command, run_command};
        let (mut app, root) = app(&["a.md", "b.md"]);
        press(&mut app, KeyCode::Char('o'), CTRL);
        typed(&mut app, "b.md");
        press(&mut app, KeyCode::Enter, NONE);
        assert_eq!(app.focus, Focus::Document);
        press(&mut app, KeyCode::Enter, NONE);
        assert!(app.active_buffer().path.ends_with("b.md"));
        assert!(app.active_view().mode.is_edit());
        // The menu's Edit and Find are about the document too.
        app.set_mode(Mode::Reading);
        app.focus_panel(Panel::Files);
        run_command(&mut app, Command::Search);
        typed(&mut app, "b");
        assert_eq!(app.active_view().search.query, "b");
        press(&mut app, KeyCode::Esc, NONE);
        app.focus_panel(Panel::Files);
        run_command(&mut app, Command::EnterEdit);
        typed(&mut app, "z");
        assert!(app.active_buffer().text.contains('z'));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_click_while_a_name_is_typed_is_on_the_file_it_is_over() {
        let (mut app, root) = app(&["a.md", "b.md", "c.md"]);
        select(&mut app, &root, "a.md");
        press(&mut app, KeyCode::Char('n'), CTRL);
        // Drawn: the folder, the name, a, b, c.
        let files = app.files_mut();
        let drawn: Vec<_> = (0..5).map(|row| files.entry_at(row)).collect();
        assert_eq!(drawn, [Some(0), None, Some(1), Some(2), Some(3)]);
        press(&mut app, KeyCode::Esc, NONE);
        select(&mut app, &root, "b.md");
        press(&mut app, KeyCode::F(2), NONE);
        // A rename is typed on its own row, and pushes nothing down.
        let files = app.files_mut();
        let drawn: Vec<_> = (0..4).map(|row| files.entry_at(row)).collect();
        assert_eq!(drawn, [Some(0), Some(1), None, Some(3)]);
        let _ = std::fs::remove_dir_all(root);
    }
}

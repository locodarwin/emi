//! The Files panel's tree, and what can be done to a file from it.
//!
//! The tree is what is on disk under one folder, with the folders that have
//! been opened spread out below their names. It holds no file's text and
//! nothing about the screen, and it lists only the folders on show, so a
//! deep tree costs what is looked at.
//!
//! Nothing here writes over a file. A name that is taken is refused, or for
//! a copy given a number, and what is deleted goes to the trash.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::core::files::is_markdown_path;

/// What a row of the tree is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The folder the panel is on, the first row.
    Root,
    Folder {
        open: bool,
    },
    Markdown,
    Other,
}

/// One row of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub path: PathBuf,
    pub name: String,
    /// How many folders below the root's own entries it is.
    pub depth: usize,
    pub kind: Kind,
}

impl Node {
    pub fn is_folder(&self) -> bool {
        matches!(self.kind, Kind::Root | Kind::Folder { .. })
    }
}

/// A folder's tree as the panel shows it, with one row selected.
#[derive(Debug, Clone)]
pub struct Tree {
    root: PathBuf,
    open: BTreeSet<PathBuf>,
    nodes: Vec<Node>,
    selection: usize,
    /// When each folder on show last changed, as of the last listing.
    seen: Vec<(PathBuf, Option<SystemTime>)>,
}

impl Tree {
    pub fn new(root: &Path) -> Tree {
        let mut tree = Tree {
            root: root.to_path_buf(),
            open: BTreeSet::new(),
            nodes: Vec::new(),
            selection: 0,
            seen: Vec::new(),
        };
        tree.refresh();
        tree
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The rows, the root's own first; there is always that one.
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn selection(&self) -> usize {
        self.selection
    }

    pub fn selected(&self) -> &Node {
        &self.nodes[self.selection]
    }

    pub fn select(&mut self, row: usize) {
        self.selection = row.min(self.nodes.len() - 1);
    }

    /// Move the selection `by` rows, stopping at the ends.
    pub fn step(&mut self, by: isize) {
        self.select(self.selection.saturating_add_signed(by));
    }

    /// Read the folders on show again. The selection stays on its file, or
    /// about where it was when that has gone.
    pub fn refresh(&mut self) {
        let kept = self.nodes.get(self.selection).map(|node| node.path.clone());
        self.nodes = vec![Node {
            path: self.root.clone(),
            name: tilde(&self.root),
            depth: 0,
            kind: Kind::Root,
        }];
        self.seen.clear();
        self.list(&self.root.clone(), 0);
        let row = kept.and_then(|path| self.row_of(&path));
        self.select(row.unwrap_or(self.selection));
    }

    fn list(&mut self, folder: &Path, depth: usize) {
        self.seen.push((folder.to_path_buf(), changed(folder)));
        for (path, name, is_folder) in entries(folder) {
            let open = is_folder && self.open.contains(&path);
            let kind = if is_folder {
                Kind::Folder { open }
            } else if is_markdown_path(&path) {
                Kind::Markdown
            } else {
                Kind::Other
            };
            self.nodes.push(Node {
                path: path.clone(),
                name,
                depth,
                kind,
            });
            if open {
                self.list(&path, depth + 1);
            }
        }
    }

    /// Read again if a folder on show has changed since the last time.
    pub fn refresh_if_changed(&mut self) {
        if self.seen.iter().any(|(path, at)| changed(path) != *at) {
            self.refresh();
        }
    }

    pub fn row_of(&self, path: &Path) -> Option<usize> {
        self.nodes.iter().position(|node| node.path == path)
    }

    /// Open the folders down to `path` and select it. Returns whether it is
    /// in this tree.
    pub fn reveal(&mut self, path: &Path) -> bool {
        let Ok(inside) = path.strip_prefix(&self.root) else {
            return false;
        };
        let mut folder = self.root.clone();
        let mut opened = false;
        for part in inside.parent().into_iter().flat_map(Path::components) {
            folder.push(part);
            opened |= self.open.insert(folder.clone());
        }
        if opened || self.row_of(path).is_none() {
            self.refresh();
        }
        let row = self.row_of(path);
        if let Some(row) = row {
            self.select(row);
        }
        row.is_some()
    }

    /// Open or close the selected folder.
    pub fn toggle(&mut self) {
        let node = self.selected();
        let Kind::Folder { open } = node.kind else {
            return;
        };
        let path = node.path.clone();
        if open {
            self.open.remove(&path);
        } else {
            self.open.insert(path);
        }
        self.refresh();
    }

    /// `Right`: open a closed folder, or go to the first thing in an open one.
    pub fn right(&mut self) {
        match self.selected().kind {
            Kind::Folder { open: false } => self.toggle(),
            Kind::Folder { open: true } | Kind::Root => {
                let depth = self.selected().depth + usize::from(self.selection > 0);
                if self
                    .nodes
                    .get(self.selection + 1)
                    .is_some_and(|next| next.depth == depth)
                {
                    self.selection += 1;
                }
            }
            Kind::Markdown | Kind::Other => {}
        }
    }

    /// `Left`: close an open folder, or go to the one this is in. On the root
    /// the panel moves up a folder.
    pub fn left(&mut self) {
        match self.selected().kind {
            Kind::Folder { open: true } => self.toggle(),
            Kind::Root => {
                if let Some(parent) = self.root.parent().map(Path::to_path_buf) {
                    // Where it was stays spread out, and selected.
                    let from = std::mem::replace(&mut self.root, parent);
                    self.open.insert(from.clone());
                    self.refresh();
                    if let Some(row) = self.row_of(&from) {
                        self.select(row);
                    }
                }
            }
            _ => {
                let folder = self.selected().path.parent().map(Path::to_path_buf);
                let row = folder.and_then(|folder| self.row_of(&folder));
                self.select(row.unwrap_or(0));
            }
        }
    }

    /// Select the next name below that starts with `letter`, going round.
    pub fn seek(&mut self, letter: char) {
        let count = self.nodes.len();
        let starts = |row: &usize| {
            let first = self.nodes[*row].name.chars().next();
            first.is_some_and(|first| first.to_lowercase().eq(letter.to_lowercase()))
        };
        let next = (1..=count).map(|by| (self.selection + by) % count);
        if let Some(row) = next.filter(|row| *row > 0).find(starts) {
            self.selection = row;
        }
    }

    /// The folder something new or pasted goes in: the selected one, or the
    /// one the selected file is in.
    pub fn target(&self) -> PathBuf {
        let node = self.selected();
        if node.is_folder() {
            return node.path.clone();
        }
        node.path.parent().unwrap_or(&self.root).to_path_buf()
    }

    /// Spread the selected folder out, to show what is about to go in it.
    pub fn open_selected(&mut self) {
        if self.selected().kind == (Kind::Folder { open: false }) {
            self.toggle();
        }
    }

    /// Keep the folders that were open so after one was renamed or moved.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        self.open = std::mem::take(&mut self.open)
            .into_iter()
            .map(|path| rebase(&path, from, to).unwrap_or(path))
            .collect();
        if let Some(root) = rebase(&self.root, from, to) {
            self.root = root;
        }
        self.refresh();
    }
}

/// `path` with `from` at its front replaced by `to`, if it is `from` or
/// something inside it.
pub fn rebase(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    // Joining nothing would leave a `/` on the end.
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

fn changed(folder: &Path) -> Option<SystemTime> {
    std::fs::metadata(folder).and_then(|m| m.modified()).ok()
}

/// A folder's contents: folders, then markdown, then the rest, each by name
/// whatever its case. Names that start with a dot are left out, and a folder
/// that cannot be read is an empty one.
fn entries(folder: &Path) -> Vec<(PathBuf, String, bool)> {
    let Ok(read) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut out: Vec<(PathBuf, String, bool)> = read
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_string();
            let path = entry.path();
            // A link to a folder is one to look in.
            let is_folder = match entry.file_type() {
                Ok(kind) if kind.is_symlink() => path.is_dir(),
                Ok(kind) => kind.is_dir(),
                Err(_) => false,
            };
            (!name.starts_with('.')).then_some((path, name, is_folder))
        })
        .collect();
    out.sort_by_cached_key(|(path, name, is_folder)| {
        let group = match (is_folder, is_markdown_path(path)) {
            (true, _) => 0,
            (false, true) => 1,
            (false, false) => 2,
        };
        (group, name.to_lowercase(), name.clone())
    });
    out
}

/// A path as people write it, with `~` for the home folder.
fn tilde(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home.and_then(|home| path.strip_prefix(home).map(Path::to_path_buf).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

// -- on disk ----------------------------------------------------------------

/// Whether anything is at `path`, a link to nowhere included.
pub fn taken(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// `name` in `folder`, if it is a name and nothing has it.
fn free(folder: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() {
        return Err("type a name".to_string());
    }
    if name == "."
        || name == ".."
        || name.contains(['/', '\0'])
        || name.contains('\\') && cfg!(windows)
    {
        return Err(format!("{name} cannot be a name"));
    }
    let path = folder.join(name);
    if taken(&path) {
        return Err(format!("there is already a {name} here"));
    }
    Ok(path)
}

/// What a new file is called: a name with no extension is a markdown file's.
/// The ` 2 notes` of `Version 1.2 notes` is not one.
pub fn new_file_name(name: &str) -> String {
    let name = name.trim();
    let extension = Path::new(name).extension();
    let extension = extension.filter(|ext| !ext.to_string_lossy().contains(' '));
    if extension.is_none() && !name.is_empty() && !name.starts_with('.') {
        format!("{name}.md")
    } else {
        name.to_string()
    }
}

/// Make an empty file.
pub fn create_file(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let name = new_file_name(name);
    let path = free(folder, &name)?;
    std::fs::File::create_new(&path).map_err(|err| format!("cannot make {name}: {err}"))?;
    Ok(path)
}

pub fn create_folder(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    let path = free(folder, name)?;
    std::fs::create_dir(&path).map_err(|err| format!("cannot make {name}: {err}"))?;
    Ok(path)
}

/// Give a file or a folder another name where it is.
pub fn rename(path: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    let folder = path.parent().ok_or("that cannot be renamed")?;
    if path.file_name().is_some_and(|old| old == name) {
        return Ok(path.to_path_buf());
    }
    match free(folder, name) {
        Ok(to) => {
            rename_to_free(path, &to).map_err(|err| format!("cannot rename it: {err}"))?;
            Ok(to)
        }
        // On a disk that does not tell case apart, a name that is only a
        // change of case is taken by the file itself.
        Err(why) => {
            let to = folder.join(name);
            let lower = |path: &Path| path.to_string_lossy().to_lowercase();
            if lower(path) != lower(&to) || !same_entry(path, &to) {
                return Err(why);
            }
            std::fs::rename(path, &to).map_err(|err| format!("cannot rename it: {err}"))?;
            Ok(to)
        }
    }
}

/// Whether two paths are one entry on the disk. A link and the file it is to
/// are two: renaming the one over the other would destroy the file.
fn same_entry(a: &Path, b: &Path) -> bool {
    let (Ok(meta_a), Ok(meta_b)) = (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b))
    else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta_a.dev(), meta_a.ino()) == (meta_b.dev(), meta_b.ino())
    }
    #[cfg(not(unix))]
    {
        !meta_a.is_symlink()
            && !meta_b.is_symlink()
            && std::fs::canonicalize(a).ok() == std::fs::canonicalize(b).ok()
    }
}

/// Rename `from` to `to`, where there was nothing a moment ago. Where the
/// system can, it is the one to refuse if something is there by now.
fn rename_to_free(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            // Not every disk knows how, a network one least of all.
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {}
            done => return done.map_err(io::Error::from),
        }
    }
    std::fs::rename(from, to)
}

/// Refuse to put a folder in itself, which a copy would never finish.
fn check_outside(from: &Path, folder: &Path) -> Result<(), String> {
    let real = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if from.is_dir() && real(folder).starts_with(real(from)) {
        return Err("a folder cannot go inside itself".to_string());
    }
    Ok(())
}

/// Copy a file or a folder into `folder`, under its own name or, when that
/// is taken, that name and `copy`.
pub fn copy_into(from: &Path, folder: &Path) -> Result<PathBuf, String> {
    check_outside(from, folder)?;
    let to = copy_name(from, folder)?;
    copy_all(from, &to).map_err(|err| format!("cannot copy it: {err}"))?;
    Ok(to)
}

/// Where a copy of `from` in `folder` goes.
pub fn copy_name(from: &Path, folder: &Path) -> Result<PathBuf, String> {
    let name = from.file_name().ok_or("that cannot be copied")?;
    let mut to = folder.join(name);
    let mut n = 1;
    while taken(&to) {
        let (stem, extension) = split_name(from);
        let mark = if n == 1 {
            " copy".to_string()
        } else {
            format!(" copy {n}")
        };
        to = folder.join(format!("{stem}{mark}{extension}"));
        n += 1;
    }
    Ok(to)
}

/// A name and its extension with the dot; a folder's is all name.
fn split_name(path: &Path) -> (String, String) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if path.is_dir() {
        return (name.to_string(), String::new());
    }
    match (path.file_stem(), path.extension()) {
        (Some(stem), Some(extension)) => (
            stem.to_string_lossy().to_string(),
            format!(".{}", extension.to_string_lossy()),
        ),
        _ => (name.to_string(), String::new()),
    }
}

/// Move a file or a folder into `folder`, keeping its name.
pub fn move_into(from: &Path, folder: &Path) -> Result<PathBuf, String> {
    check_outside(from, folder)?;
    let name = from.file_name().ok_or("that cannot be moved")?;
    let to = folder.join(name);
    if to == from {
        return Err(format!("{} is already here", name.display()));
    }
    let to = free(folder, &name.to_string_lossy())?;
    match rename_to_free(from, &to) {
        // To another disk it is a copy, and the first one goes only once
        // the second is whole.
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
            copy_all(from, &to).map_err(|err| format!("cannot move it: {err}"))?;
            delete(from).map_err(|err| format!("copied, but cannot remove the first: {err}"))?;
        }
        done => done.map_err(|err| format!("cannot move it: {err}"))?,
    }
    Ok(to)
}

/// Copy `from` to `to`, where there is nothing. A copy that fails partway is
/// taken away again.
fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    let done = copy_tree(from, to);
    // Not when it was `to` turning out to exist: that is someone else's.
    if let Err(err) = &done
        && err.kind() != io::ErrorKind::AlreadyExists
    {
        let _ = delete(to);
    }
    done
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    #[cfg(unix)]
    if meta.is_symlink() {
        return std::os::unix::fs::symlink(std::fs::read_link(from)?, to);
    }
    if meta.is_dir() {
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        return std::fs::set_permissions(to, meta.permissions());
    }
    if !meta.is_file() && !meta.is_symlink() {
        // A pipe or a device would never end.
        return Err(io::Error::other(format!(
            "{} is not a file or a folder",
            from.display()
        )));
    }
    std::fs::File::create_new(to)?;
    std::fs::copy(from, to).map(|_| ())
}

/// Remove a file or a folder for good. A link goes and what it is to stays.
pub fn delete(path: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(path)?.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// How many files are in a folder, all the way down, counting no further
/// than `most`.
pub fn count_files(folder: &Path, most: usize) -> usize {
    let mut found = 0;
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                folders.push(entry.path());
            } else {
                found += 1;
            }
            if found >= most {
                return most;
            }
        }
    }
    found
}

// -- the trash --------------------------------------------------------------

/// Where this user's trash is: the desktop's, so a file manager can put a
/// file back.
pub fn home_trash() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    if cfg!(target_os = "macos") {
        return Some(home.join(".Trash"));
    }
    if !cfg!(unix) {
        return None;
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute());
    Some(
        data.unwrap_or_else(|| home.join(".local/share"))
            .join("Trash"),
    )
}

/// Move `path` to the trash: `home`, or for a file on another disk the one
/// at the top of that disk. An error means it is still where it was.
pub fn trash(path: &Path, home: &Path) -> io::Result<()> {
    // The folder it is in, as it really is; the file itself may be a link.
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("that cannot be deleted"))?;
    let folder = std::fs::canonicalize(path.parent().unwrap_or(Path::new(".")))?;
    let path = folder.join(name);
    if cfg!(target_os = "macos") {
        return into_trash(&path, home, None);
    }
    match into_trash(&path, home, Some(&path)) {
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
            let (top, trash) = disk_trash(&folder)?;
            let inside = path.strip_prefix(&top).unwrap_or(&path);
            into_trash(&path, &trash, Some(inside))
        }
        done => done,
    }
}

/// Move `path` into one trash folder, under a name nothing there has. `from`
/// is what its note says about where it was; `None` leaves no note, which is
/// how a Mac's works.
fn into_trash(path: &Path, trash: &Path, from: Option<&Path>) -> io::Result<()> {
    let files = if from.is_some() {
        trash.join("files")
    } else {
        trash.to_path_buf()
    };
    let notes = trash.join("info");
    private_folder(&files)?;
    if from.is_some() {
        private_folder(&notes)?;
    }
    let (stem, extension) = split_name(path);
    for n in 1.. {
        let name = if n == 1 {
            format!("{stem}{extension}")
        } else {
            format!("{stem} {n}{extension}")
        };
        let to = files.join(&name);
        if taken(&to) {
            continue;
        }
        let Some(from) = from else {
            return std::fs::rename(path, &to);
        };
        // The note first: making it is what claims the name.
        let note = notes.join(format!("{name}.trashinfo"));
        match std::fs::File::create_new(&note) {
            Ok(mut file) => {
                let text = format!(
                    "[Trash Info]\nPath={}\nDeletionDate={}\n",
                    escape(from),
                    now()
                );
                let done = io::Write::write_all(&mut file, text.as_bytes())
                    .and_then(|()| std::fs::rename(path, &to));
                if done.is_err() {
                    let _ = std::fs::remove_file(&note);
                }
                return done;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    unreachable!("some number is free")
}

fn private_folder(path: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// The top of the disk `folder` is on, and this user's trash there.
#[cfg(unix)]
fn disk_trash(folder: &Path) -> io::Result<(PathBuf, PathBuf)> {
    use std::os::unix::fs::MetadataExt;
    let disk = std::fs::metadata(folder)?.dev();
    let mut top = folder.to_path_buf();
    while let Some(parent) = top.parent() {
        if std::fs::metadata(parent)?.dev() != disk {
            break;
        }
        top = parent.to_path_buf();
    }
    // Whoever is running this owns what it makes.
    let probe = std::env::temp_dir().join(format!("emi-who-{}", std::process::id()));
    let user = std::fs::metadata("/proc/self")
        .map(|meta| meta.uid())
        .or_else(|_| {
            std::fs::File::create_new(&probe)?;
            let user = std::fs::metadata(&probe).map(|meta| meta.uid());
            std::fs::remove_file(&probe)?;
            user
        })?;
    let trash = top.join(format!(".Trash-{user}"));
    // Not one that is a link to somewhere else.
    if std::fs::symlink_metadata(&trash).is_ok_and(|meta| !meta.is_dir()) {
        return Err(io::Error::other("the trash on that disk is not a folder"));
    }
    Ok((top, trash))
}

#[cfg(not(unix))]
fn disk_trash(_: &Path) -> io::Result<(PathBuf, PathBuf)> {
    Err(io::Error::other("there is no trash on that disk"))
}

/// A path as a trash note writes it: every byte a URL would escape, escaped.
fn escape(path: &Path) -> String {
    #[cfg(unix)]
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()).to_vec();
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().into_owned().into_bytes();
    let mut out = String::new();
    for byte in bytes {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The local time as a trash note writes it. The clock's own zone is `date`'s
/// to know; without it the note is in UTC, which only shows the wrong hour.
fn now() -> String {
    let format = "+%Y-%m-%dT%H:%M:%S";
    if let Ok(out) = std::process::Command::new("date").arg(format).output()
        && out.status.success()
        && let Ok(text) = String::from_utf8(out.stdout)
    {
        return text.trim().to_string();
    }
    let seconds = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let (days, rest) = (seconds as i64 / 86400, seconds % 86400);
    // Days to a date, by the civil calendar's 400-year cycle.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A folder of its own holding `spec`; a trailing `/` makes a folder.
    fn folder(spec: &[&str]) -> PathBuf {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("emi-tree-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("root");
        for item in spec {
            let path = root.join(item);
            if item.ends_with('/') {
                std::fs::create_dir_all(&path).expect("folder");
            } else {
                std::fs::create_dir_all(path.parent().expect("parent")).expect("parent");
                std::fs::write(&path, format!("text of {item}")).expect("file");
            }
        }
        std::fs::canonicalize(root).expect("root")
    }

    fn names(tree: &Tree) -> Vec<String> {
        let rows = tree.nodes()[1..].iter();
        rows.map(|node| format!("{}{}", "  ".repeat(node.depth), node.name))
            .collect()
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).expect("read")
    }

    #[test]
    fn folders_come_first_then_markdown_then_the_rest() {
        let root = folder(&["b.md", "A.md", "zoo/x.md", "data.csv", ".hidden", "Art/"]);
        let mut tree = Tree::new(&root);
        assert_eq!(names(&tree), ["Art", "zoo", "A.md", "b.md", "data.csv"]);
        tree.select(2);
        tree.right();
        assert_eq!(
            names(&tree),
            ["Art", "zoo", "  x.md", "A.md", "b.md", "data.csv"]
        );
        tree.right();
        assert_eq!(tree.selected().name, "x.md");
        tree.left();
        assert_eq!(tree.selected().name, "zoo");
        tree.left();
        assert_eq!(names(&tree).len(), 5, "closed again");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn right_on_an_empty_folder_stays_there() {
        let root = folder(&["empty/", "a.md"]);
        let mut tree = Tree::new(&root);
        tree.right();
        assert_eq!(tree.selected().name, "empty");
        tree.right();
        tree.right();
        assert_eq!(tree.selected().name, "empty", "a.md is not in it");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn left_on_the_root_goes_up_and_leaves_the_folder_open() {
        let root = folder(&["in/a.md", "b.md"]);
        let mut tree = Tree::new(&root.join("in"));
        tree.left();
        assert_eq!(tree.root(), root);
        assert_eq!(tree.selected().name, "in");
        assert_eq!(names(&tree), ["in", "  a.md", "b.md"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn revealing_a_file_opens_the_way_to_it() {
        let root = folder(&["a/b/deep.md", "top.md"]);
        let mut tree = Tree::new(&root);
        assert!(tree.reveal(&root.join("a/b/deep.md")));
        assert_eq!(tree.selected().name, "deep.md");
        assert!(!tree.reveal(Path::new("/elsewhere.md")));
        assert_eq!(tree.selected().name, "deep.md");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_change_on_disk_shows_and_the_selection_stays_on_its_file() {
        let root = folder(&["b.md", "c.md"]);
        let mut tree = Tree::new(&root);
        tree.select(2);
        std::fs::write(root.join("a.md"), "").expect("write");
        // Two changes in one tick of the clock would look like none.
        tree.seen[0].1 = None;
        tree.refresh_if_changed();
        assert_eq!(names(&tree), ["a.md", "b.md", "c.md"]);
        assert_eq!(tree.selected().name, "c.md");
        std::fs::remove_file(root.join("c.md")).expect("remove");
        tree.refresh();
        assert_eq!(tree.selected().name, "b.md");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_letter_goes_to_the_next_name_that_starts_with_it() {
        let root = folder(&["apple.md", "Avocado.md", "bean.md"]);
        let mut tree = Tree::new(&root);
        let mut go = |letter| {
            tree.seek(letter);
            tree.selected().name.clone()
        };
        assert_eq!(go('a'), "apple.md");
        assert_eq!(go('a'), "Avocado.md");
        assert_eq!(go('a'), "apple.md");
        assert_eq!(go('z'), "apple.md");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_new_file_is_markdown_and_never_replaces_one() {
        let root = folder(&["ideas.md"]);
        assert_eq!(create_file(&root, "plan"), Ok(root.join("plan.md")));
        assert_eq!(create_file(&root, "x.txt"), Ok(root.join("x.txt")));
        assert!(create_file(&root, "ideas").is_err());
        assert_eq!(read(&root.join("ideas.md")), "text of ideas.md");
        for bad in ["", " ", "..", "a/b"] {
            assert!(create_file(&root, bad).is_err(), "{bad:?}");
            assert!(create_folder(&root, bad).is_err(), "{bad:?}");
        }
        assert_eq!(create_folder(&root, "art"), Ok(root.join("art")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn renaming_refuses_a_name_that_is_taken() {
        let root = folder(&["a.md", "b.md", "in/c.md"]);
        assert!(rename(&root.join("a.md"), "b.md").is_err());
        assert_eq!(read(&root.join("b.md")), "text of b.md");
        assert_eq!(rename(&root.join("a.md"), "A.md"), Ok(root.join("A.md")));
        assert_eq!(rename(&root.join("in"), "out"), Ok(root.join("out")));
        assert_eq!(read(&root.join("out/c.md")), "text of in/c.md");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn copies_get_a_name_of_their_own() {
        let root = folder(&["a.md", "in/deep/c.md", "in/d.md"]);
        assert_eq!(
            copy_into(&root.join("a.md"), &root),
            Ok(root.join("a copy.md"))
        );
        assert_eq!(
            copy_into(&root.join("a.md"), &root),
            Ok(root.join("a copy 2.md"))
        );
        assert_eq!(read(&root.join("a copy 2.md")), "text of a.md");
        assert_eq!(copy_into(&root.join("in"), &root), Ok(root.join("in copy")));
        assert_eq!(
            read(&root.join("in copy/deep/c.md")),
            "text of in/deep/c.md"
        );
        assert!(copy_into(&root.join("in"), &root.join("in/deep")).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn moving_never_replaces_and_never_goes_inside_itself() {
        let root = folder(&["a.md", "in/a.md", "in/deep/", "b.md"]);
        assert!(move_into(&root.join("a.md"), &root.join("in")).is_err());
        assert_eq!(read(&root.join("in/a.md")), "text of in/a.md");
        assert_eq!(read(&root.join("a.md")), "text of a.md");
        assert!(move_into(&root.join("in"), &root.join("in/deep")).is_err());
        assert!(move_into(&root.join("b.md"), &root).is_err());
        assert_eq!(
            move_into(&root.join("b.md"), &root.join("in")),
            Ok(root.join("in/b.md"))
        );
        assert!(!root.join("b.md").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_trash_keeps_the_file_and_where_it_was() {
        let root = folder(&["my notes.md", "again/my notes.md", "gone/x.md"]);
        let bin = root.join("Trash");
        trash(&root.join("my notes.md"), &bin).expect("trash");
        trash(&root.join("again/my notes.md"), &bin).expect("trash");
        trash(&root.join("gone"), &bin).expect("trash");
        assert!(!root.join("my notes.md").exists());
        assert_eq!(read(&bin.join("files/my notes.md")), "text of my notes.md");
        assert_eq!(
            read(&bin.join("files/my notes 2.md")),
            "text of again/my notes.md"
        );
        assert!(bin.join("files/gone/x.md").exists());
        let note = read(&bin.join("info/my notes 2.md.trashinfo"));
        assert!(note.starts_with("[Trash Info]\nPath=/"), "{note}");
        assert!(
            note.contains("/again/my%20notes.md\nDeletionDate=20"),
            "{note}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_what_goes_and_not_what_it_is_to() {
        let root = folder(&["real/x.md"]);
        let link = root.join("link");
        std::os::unix::fs::symlink(root.join("real"), &link).expect("link");
        let copied = copy_into(&link, &root.join("real")).expect_err("inside itself");
        assert!(copied.contains("inside itself"));
        delete(&link).expect("delete");
        assert!(root.join("real/x.md").exists() && !taken(&link));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_folders_open_state_follows_it_when_it_moves() {
        let root = folder(&["a/b/c.md"]);
        let mut tree = Tree::new(&root);
        tree.reveal(&root.join("a/b/c.md"));
        let to = rename(&root.join("a"), "z").expect("rename");
        tree.moved(&root.join("a"), &to);
        assert_eq!(names(&tree), ["z", "  b", "    c.md"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn files_in_a_folder_are_counted_up_to_a_limit() {
        let root = folder(&["a.md", "in/b.md", "in/c.md"]);
        assert_eq!(count_files(&root, 100), 3);
        assert_eq!(count_files(&root, 2), 2);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_new_name_gets_an_extension_unless_it_has_one() {
        for (typed, name) in [
            (" plan ", "plan.md"),
            ("plan.txt", "plan.txt"),
            ("Version 1.2 notes", "Version 1.2 notes.md"),
            (".gitignore", ".gitignore"),
        ] {
            assert_eq!(new_file_name(typed), name);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_renamed_over_the_file_it_is_to() {
        let root = folder(&["README.md"]);
        let link = root.join("readme.md");
        std::os::unix::fs::symlink("README.md", &link).expect("link");
        let before = std::fs::read(root.join("README.md")).expect("read");
        assert!(rename(&link, "README.md").is_err());
        assert_eq!(std::fs::read(root.join("README.md")).expect("read"), before);
        assert!(taken(&link));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_file_that_turns_up_at_the_last_moment_is_not_renamed_over() {
        let root = folder(&["a.md", "b.md"]);
        let done = rename_to_free(&root.join("a.md"), &root.join("b.md"));
        // Where the system can refuse, it does.
        if cfg!(target_os = "linux") {
            assert_eq!(
                done.expect_err("there").kind(),
                io::ErrorKind::AlreadyExists
            );
            assert!(root.join("a.md").exists());
        }
        let _ = std::fs::remove_dir_all(root);
    }
}

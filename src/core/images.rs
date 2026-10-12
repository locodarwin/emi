//! Images, decoded once and kept, for a terminal that can draw them.
//!
//! A markdown image names a file; the rendered document carries the
//! placeholder and the [`ImageStore`] carries the pixels. Each file is
//! decoded the first time something asks for it and again only when its
//! modification time moves, so a relayout - which asks about every image in
//! the document - costs nothing after the first. A file that cannot be read
//! or decoded is kept too, as the reason, so it is not retried on every
//! relayout either.
//!
//! Pixels are kept at most [`MAX_SIDE`] on the longer side. The terminal
//! scales to the cell box it is asked for, and a terminal cell box is never
//! wider than a screen, so what is sent is what can be seen.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::core::links;

/// The longest side an image is kept and transmitted at, in pixels.
pub const MAX_SIDE: u32 = 1024;

/// A decoded image: its id in the terminal, its size, and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    /// The id the image is transmitted under. Unique for the session, and
    /// new each time the file changes, so a terminal that still holds the
    /// old pixels is never asked to show them again.
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub data: Pixels,
}

/// The bytes a picture is sent as. A PNG that needed no scaling goes as the
/// file, which the terminal decodes itself and which is a quarter the size
/// of the pixels; anything else goes as RGBA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pixels {
    Rgba(Vec<u8>),
    Png(Vec<u8>),
}

#[derive(Debug)]
struct Entry {
    mtime: Option<SystemTime>,
    result: Result<Loaded, String>,
}

/// Every image asked about so far.
#[derive(Debug, Default)]
pub struct ImageStore {
    entries: HashMap<PathBuf, Entry>,
    next_id: u32,
    /// Ids whose pixels were replaced or dropped: the terminal still holds
    /// them until it is told to let go. Drained by whoever talks to it.
    pub retired: Vec<u32>,
}

impl ImageStore {
    /// The image at `path`, decoded now if it has not been, or again if the
    /// file has changed since.
    pub fn get(&mut self, path: &Path) -> Result<&Loaded, String> {
        let mtime = std::fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok();
        let fresh = self.entries.get(path).is_some_and(|entry| {
            entry.mtime == mtime && (mtime.is_some() || entry.result.is_err())
        });
        if !fresh {
            if let Some(old) = self.entries.remove(path)
                && let Ok(loaded) = old.result
            {
                self.retired.push(loaded.id);
            }
            let result = decode(path).map(|(width, height, data)| {
                self.next_id += 1;
                Loaded {
                    id: self.next_id,
                    width,
                    height,
                    data,
                }
            });
            self.entries
                .insert(path.to_path_buf(), Entry { mtime, result });
        }
        self.entries[path].result.as_ref().map_err(String::clone)
    }

    /// The pixel size of the image at `path`, if it decodes.
    pub fn size_of(&mut self, path: &Path) -> Option<(u32, u32)> {
        self.get(path)
            .ok()
            .map(|loaded| (loaded.width, loaded.height))
    }

    /// The image at `path` if it has been decoded. Asks nothing new.
    pub fn loaded(&self, path: &Path) -> Option<&Loaded> {
        self.entries
            .get(path)
            .and_then(|entry| entry.result.as_ref().ok())
    }

    /// The image transmitted as `id`, if any.
    pub fn by_id(&self, id: u32) -> Option<&Loaded> {
        self.entries
            .values()
            .filter_map(|entry| entry.result.as_ref().ok())
            .find(|loaded| loaded.id == id)
    }

    /// Why the image at `path` is not shown, if it is not. Asks nothing new.
    pub fn failure(&self, path: &Path) -> Option<&str> {
        self.entries
            .get(path)
            .and_then(|entry| entry.result.as_ref().err())
            .map(String::as_str)
    }
}

/// Where an image target points, from the file that names it: a relative
/// path resolves against that file's directory. `None` for a URL, which emi
/// does not fetch, and for an empty target.
pub fn locate(current_file: &Path, target: &str) -> Option<PathBuf> {
    let target = target.trim();
    if target.is_empty() || links::is_external(target) {
        return None;
    }
    let path = Path::new(target);
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    let dir = current_file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    Some(dir.join(path))
}

/// Decode `path`: its size, and its bytes to send, scaled down to
/// [`MAX_SIDE`] if it is larger.
fn decode(path: &Path) -> Result<(u32, u32, Pixels), String> {
    let bytes = std::fs::read(path).map_err(|err| format!("cannot read: {err}"))?;
    let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|err| format!("cannot read: {err}"))?;
    let is_png = reader.format() == Some(image::ImageFormat::Png);
    let decoded = reader
        .decode()
        .map_err(|err| format!("cannot decode: {}", first_line(&err.to_string())))?;
    let (width, height) = (decoded.width(), decoded.height());
    if width.max(height) > MAX_SIDE {
        let scaled = decoded
            .resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle)
            .to_rgba8();
        return Ok((
            scaled.width(),
            scaled.height(),
            Pixels::Rgba(scaled.into_raw()),
        ));
    }
    if is_png {
        return Ok((width, height, Pixels::Png(bytes)));
    }
    Ok((width, height, Pixels::Rgba(decoded.to_rgba8().into_raw())))
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or(text).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::{ImageStore, MAX_SIDE, Pixels, locate};
    use std::path::{Path, PathBuf};

    fn png(dir: &Path, name: &str, width: u32, height: u32) -> PathBuf {
        let path = dir.join(name);
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
        img.save(&path).unwrap();
        path
    }

    #[test]
    fn a_target_resolves_beside_the_file_and_a_url_does_not() {
        let file = Path::new("/notes/sub/note.md");
        assert_eq!(
            locate(file, "cat.png"),
            Some(PathBuf::from("/notes/sub/cat.png"))
        );
        assert_eq!(
            locate(file, "../img/cat.png"),
            Some(PathBuf::from("/notes/sub/../img/cat.png"))
        );
        assert_eq!(
            locate(file, "/abs/cat.png"),
            Some(PathBuf::from("/abs/cat.png"))
        );
        assert_eq!(locate(file, "https://x.y/cat.png"), None);
        assert_eq!(locate(file, ""), None);
        // A bare file name has `Some("")` for a parent, which is not a
        // directory to join against.
        assert_eq!(
            locate(Path::new("note.md"), "cat.png"),
            Some(PathBuf::from("./cat.png"))
        );
    }

    #[test]
    fn an_image_decodes_once_and_again_when_the_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = png(dir.path(), "a.png", 40, 30);
        let mut store = ImageStore::default();
        let first = store.get(&path).unwrap().clone();
        assert_eq!((first.width, first.height), (40, 30));
        // A PNG that fits goes as the file.
        assert_eq!(first.data, Pixels::Png(std::fs::read(&path).unwrap()));
        assert_eq!(first.id, 1);
        assert_eq!(store.get(&path).unwrap().id, 1);
        assert_eq!(store.size_of(&path), Some((40, 30)));
        // The file changes, and its mtime moves on: a new id, the old one
        // retired.
        png(dir.path(), "a.png", 20, 10);
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        let second = store.get(&path).unwrap().clone();
        assert_eq!((second.width, second.height), (20, 10));
        assert_eq!(second.id, 2);
        assert_eq!(store.retired, vec![1]);
    }

    #[test]
    fn a_large_image_is_kept_at_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let path = png(dir.path(), "wide.png", 2048, 256);
        let mut store = ImageStore::default();
        let loaded = store.get(&path).unwrap();
        assert_eq!((loaded.width, loaded.height), (MAX_SIDE, 128));
        // Scaled, so sent as pixels.
        match &loaded.data {
            Pixels::Rgba(rgba) => assert_eq!(rgba.len(), (MAX_SIDE * 128 * 4) as usize),
            Pixels::Png(_) => panic!("a scaled picture is not the file"),
        }
        // A JPEG goes as pixels whatever its size.
        let jpeg = dir.path().join("photo.jpg");
        image::RgbImage::from_pixel(8, 4, image::Rgb([200, 100, 50]))
            .save(&jpeg)
            .unwrap();
        let loaded = store.get(&jpeg).unwrap();
        assert_eq!((loaded.width, loaded.height), (8, 4));
        assert!(matches!(&loaded.data, Pixels::Rgba(rgba) if rgba.len() == 8 * 4 * 4));
    }

    #[test]
    fn a_missing_or_broken_file_is_a_reason_and_is_not_retried() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = ImageStore::default();
        let missing = dir.path().join("nope.png");
        assert!(store.get(&missing).unwrap_err().starts_with("cannot read"));
        assert!(store.failure(&missing).is_some());
        let broken = dir.path().join("broken.png");
        std::fs::write(&broken, b"not a png at all").unwrap();
        assert!(
            store.get(&broken).unwrap_err().starts_with("cannot decode"),
            "{:?}",
            store.get(&broken)
        );
        assert_eq!(store.size_of(&broken), None);
        assert!(store.retired.is_empty());
    }
}

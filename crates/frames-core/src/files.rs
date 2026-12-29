//! Reading a project's files, with changes laid over them that aren't on disk yet.
//!
//! Everything that reads a project goes through [`Files`]. That way a change can be tried and checked before any
//! file is touched (`relocate.rs` does), and an editor can check a project with its unsaved text in it.

use crate::paths;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// A text file as it was read.
#[derive(Debug)]
pub struct Source {
    pub path: PathBuf,
    /// Without a byte-order mark. Line ends are as they are in the file.
    pub text: String,
    pub byte_order_mark: bool,
}

impl Source {
    /// The line and column of a byte, both counted from 1, the column in characters.
    pub fn line_column(&self, at: usize) -> (usize, usize) {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        let before = &self.text[..at];
        let line_start = before.rfind('\n').map_or(0, |n| n + 1);
        (before.matches('\n').count() + 1, before[line_start..].chars().count() + 1)
    }

    /// The whole file with other text in it, as it goes to disk.
    pub fn bytes_with(&self, text: &str) -> Vec<u8> {
        let mark: &[u8] = if self.byte_order_mark { b"\xEF\xBB\xBF" } else { b"" };
        [mark, text.as_bytes()].concat()
    }
}

/// One replacement in a file: these bytes become this text.
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub span: Range<usize>,
    pub text: String,
}

/// The text with every edit made. They can come in any order, but can't overlap.
pub fn apply(text: &str, edits: &[Edit]) -> String {
    let mut edits: Vec<&Edit> = edits.iter().collect();
    edits.sort_by_key(|e| e.span.start);
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for e in edits {
        assert!(at <= e.span.start, "edits overlap");
        out.push_str(&text[at..e.span.start]);
        out.push_str(&e.text);
        at = e.span.end;
    }
    out.push_str(&text[at..]);
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum ReadError {
    Missing,
    NotUtf8,
    Other(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            ReadError::Missing => write!(f, "the file doesn't exist"),
            ReadError::NotUtf8 => write!(f, "the file isn't UTF-8 text, the only encoding Frames reads so far"),
            ReadError::Other(e) => write!(f, "the file can't be read: {e}"),
        }
    }
}

/// The disk, with changes laid over it.
#[derive(Default)]
pub struct Files {
    texts: HashMap<PathBuf, String>,
    /// A file or folder to see at another place than where it is.
    moved: Option<(PathBuf, PathBuf)>,
    read: RefCell<HashMap<PathBuf, Rc<Source>>>,
}

impl Files {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sees a file with this text, whatever is on disk.
    pub fn set_text(&mut self, path: PathBuf, text: String) {
        self.read.borrow_mut().remove(&path);
        self.texts.insert(path, text);
    }

    /// Sees the file or folder `from` at `to`.
    pub fn set_moved(&mut self, from: PathBuf, to: PathBuf) {
        self.read.borrow_mut().clear();
        self.moved = Some((from, to));
    }

    /// Where a path really is on disk; None when it has been moved away.
    fn on_disk(&self, path: &Path) -> Option<PathBuf> {
        let Some((from, to)) = &self.moved else { return Some(path.to_path_buf()) };
        if let Ok(rest) = path.strip_prefix(to) {
            // joining an empty path would add a / to a file's name
            return Some(if rest.as_os_str().is_empty() { from.clone() } else { from.join(rest) });
        }
        (!path.starts_with(from)).then(|| path.to_path_buf())
    }

    pub fn is_file(&self, path: &Path) -> bool {
        self.texts.contains_key(path) || self.on_disk(path).is_some_and(|p| p.is_file())
    }

    pub fn is_dir(&self, path: &Path) -> bool {
        self.on_disk(path).is_some_and(|p| p.is_dir())
    }

    pub fn read(&self, path: &Path) -> Result<Rc<Source>, ReadError> {
        if let Some(source) = self.read.borrow().get(path) {
            return Ok(source.clone());
        }
        let source = match self.texts.get(path) {
            Some(text) => Source { path: path.into(), text: text.clone(), byte_order_mark: false },
            None => {
                let real = self.on_disk(path).ok_or(ReadError::Missing)?;
                let bytes = std::fs::read(real).map_err(|e| match e.kind() {
                    std::io::ErrorKind::NotFound => ReadError::Missing,
                    _ => ReadError::Other(e.to_string()),
                })?;
                let text = String::from_utf8(bytes).map_err(|_| ReadError::NotUtf8)?;
                match text.strip_prefix('\u{FEFF}') {
                    Some(rest) => Source { path: path.into(), text: rest.into(), byte_order_mark: true },
                    None => Source { path: path.into(), text, byte_order_mark: false },
                }
            }
        };
        let source = Rc::new(source);
        self.read.borrow_mut().insert(path.into(), source.clone());
        Ok(source)
    }

    /// Every file under a folder, sorted by path. Hidden ones are left out, and with `git_rules` also what Git
    /// ignores.
    pub fn list(&self, folder: &Path, git_rules: bool) -> Vec<PathBuf> {
        let walk = |root: &Path| -> Vec<PathBuf> {
            ignore::WalkBuilder::new(root)
                .standard_filters(false)
                .hidden(true)
                .git_ignore(git_rules)
                .git_exclude(git_rules)
                .git_global(git_rules)
                .parents(git_rules)
                .require_git(false)
                .build()
                .flatten()
                .filter(|e| e.file_type().is_some_and(|t| t.is_file()) || e.path().is_file())
                .map(|e| e.into_path())
                .collect()
        };
        let mut found: BTreeSet<PathBuf> = walk(folder).into_iter().collect();
        if let Some((from, to)) = &self.moved {
            found.retain(|p| !p.starts_with(from));
            if from.exists() {
                found.extend(walk(from).into_iter().map(|p| match p.strip_prefix(from) {
                    Ok(rest) if !rest.as_os_str().is_empty() => to.join(rest),
                    _ => to.clone(),
                }));
            }
            found.retain(|p| p.starts_with(folder));
        }
        found.into_iter().collect()
    }

    /// The files right inside a folder, sorted.
    pub fn list_here(&self, folder: &Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && self.is_file(p))
            .collect();
        if let Some((_, to)) = &self.moved
            && paths::folder(to) == folder
            && self.is_file(to)
        {
            found.push(to.clone());
        }
        found.sort();
        found.dedup();
        found
    }
}

/// Writes a file so that it's either the old one or the new one, whatever happens in between.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // through a link, the file it leads to is the one to change
    let path = std::fs::canonicalize(path)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.{}.frames-tmp", std::process::id()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary)?;
        file.write_all(bytes)?;
        file.set_permissions(std::fs::metadata(&path)?.permissions())?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, &path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_change_only_their_own_bytes() {
        let edits = [Edit { span: 4..5, text: "XX".into() }, Edit { span: 0..1, text: "".into() }];
        assert_eq!(apply("a\r\nbcd", &edits), "\r\nbXXd");
    }

    #[test]
    fn a_moved_folder_is_seen_at_its_new_place_only() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::create_dir_all(d.join("a/sub")).unwrap();
        std::fs::write(d.join("a/sub/x.md"), "x").unwrap();
        std::fs::write(d.join("y.md"), "\u{FEFF}y").unwrap();
        let mut files = Files::new();
        files.set_moved(d.join("a"), d.join("b"));
        assert!(!files.is_file(&d.join("a/sub/x.md")));
        assert_eq!(files.read(&d.join("a/sub/x.md")).unwrap_err(), ReadError::Missing);
        assert_eq!(files.read(&d.join("b/sub/x.md")).unwrap().text, "x");
        assert_eq!(files.list(d, false), [d.join("b/sub/x.md"), d.join("y.md")]);
        let y = files.read(&d.join("y.md")).unwrap();
        assert_eq!((y.text.as_str(), y.byte_order_mark), ("y", true));
        assert_eq!(y.bytes_with("z"), "\u{FEFF}z".as_bytes());
    }

    #[test]
    fn lines_and_columns_count_characters() {
        let s = Source { path: "a".into(), text: "é\r\nüb".into(), byte_order_mark: false };
        assert_eq!(s.line_column(0), (1, 1));
        assert_eq!(s.line_column(6), (2, 2));
        assert_eq!(s.line_column(99), (2, 3));
    }
}

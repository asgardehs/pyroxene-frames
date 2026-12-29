//! Moving or renaming a file or folder, and changing every reference to it.
//!
//! It works on a folder, not on an open project: two DITA maps can use the same topic, and both have to change, whichever
//! of them is open. Nothing is written before the result has been checked. The folder is read again as it would be
//! afterwards (`Files` lays the change over the disk), and every reference has to lead where it did before.

use crate::files::{Edit, Files, Source, apply};
use crate::formats::markdown::{self, Options};
use crate::formats::{MARKDOWN, mkdocs, plain, xmlfile};
use crate::paths::{self, extension, folder};
use crate::project::{Error, Problem, Result, Severity, absolute, error};
use crate::reference::{Reference, Target, Written};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// What a move would do.
pub struct Plan {
    pub from: PathBuf,
    pub to: PathBuf,
    pub changes: Vec<Change>,
    /// References Frames can see but not change, and places that still name the old file.
    pub leftovers: Vec<Problem>,
    /// How many files were read for references.
    pub read: usize,
}

pub struct Change {
    pub source: Rc<Source>,
    /// How many references change in it.
    pub references: usize,
    pub text: String,
}

struct Scanned {
    source: Rc<Source>,
    references: Vec<Reference>,
    /// For an `mkdocs.yml`, where its pages are.
    docs: Option<PathBuf>,
}

/// What a file is read as, which its name decides.
#[derive(PartialEq)]
enum ReadAs {
    MkDocs,
    Frames,
    Markdown,
    Xml,
}

fn read_as(path: &Path) -> Option<ReadAs> {
    match path.file_name()?.to_str()? {
        "mkdocs.yml" | "mkdocs.yaml" => return Some(ReadAs::MkDocs),
        plain::FILE => return Some(ReadAs::Frames),
        _ => {}
    }
    match extension(path).as_str() {
        e if MARKDOWN.contains(&e) => Some(ReadAs::Markdown),
        "dita" | "ditamap" | "xml" | "dbk" | "docbook" | "db" | "ent" | "dtd" | "mod" => Some(ReadAs::Xml),
        _ => None,
    }
}

/// Works out what moving `from` to `to` takes, looking for references in the folder `within`. When `to` is a folder that
/// exists, it moves into that.
pub fn plan(within: &Path, from: &Path, to: &Path) -> Result<Plan> {
    let (within, from, mut to) = (absolute(within)?, absolute(from)?, absolute(to)?);
    if !from.exists() {
        return error(format!("{} doesn't exist", from.display()));
    }
    if to.is_dir() && to != from {
        to.push(from.file_name().unwrap_or_default());
    }
    if to == from {
        return error("That's where it is already");
    }
    if to.symlink_metadata().is_ok() {
        return error(format!("{} exists already, and a move never replaces a file", to.display()));
    }
    if to.starts_with(&from) {
        return error("A folder can't move into itself");
    }
    for path in [&from, &to] {
        if !path.starts_with(&within) || *path == within {
            return error(format!("{} isn't inside {}, the folder being looked through", path.display(), within.display()));
        }
    }

    if from.is_file() && read_as(&from).is_some() && read_as(&from) != read_as(&to) {
        return error(format!("{} wouldn't be the same kind of file under the name {}", from.display(), to.display()));
    }

    let moved = |p: &Path| match p.strip_prefix(&from) {
        Ok(rest) if rest.as_os_str().is_empty() => to.clone(),
        Ok(rest) => to.join(rest),
        Err(_) => p.to_path_buf(),
    };
    let files = Files::new();
    let before = scan(&files, &within);
    let mut after = Files::new();
    after.set_moved(from.clone(), to.clone());
    let (mut changes, mut leftovers) = (vec![], vec![]);
    for Scanned { source, references, docs } in &before {
        let path = moved(&source.path);
        if let Some(docs) = docs {
            // where it will look for its pages has to be where they will be
            let way = paths::relative(folder(&source.path), docs).unwrap_or_default();
            if paths::normalize(&folder(&path).join(way)) != moved(docs) {
                let (file, docs) = (source.path.display(), docs.display());
                return error(format!("{file} has its pages in {docs}, so one can't move without the other"));
            }
        }
        let mut edits = vec![];
        for r in references {
            let Some(file) = r.file(&source.path) else { continue };
            let base = r.base.as_deref().unwrap_or(folder(&source.path));
            let base = if r.base.is_some() { moved(base) } else { folder(&path).to_path_buf() };
            let wanted = moved(&file);
            let now = Reference { base: Some(base.clone()), ..r.clone() }.file(&path);
            if now.as_ref() == Some(&wanted) {
                continue;
            }
            match r.rewritten(&base, &wanted) {
                Some(text) => edits.push(Edit { span: r.span.clone(), text }),
                None => leftovers.push(leftover(source, r.span.start, format!("Frames can't change this reference to {}", r.value))),
            }
        }
        if !edits.is_empty() {
            let text = apply(&source.text, &edits);
            after.set_text(path, text.clone());
            changes.push(Change { source: source.clone(), references: edits.len(), text });
        }
    }
    let result = scan(&after, &within);
    check(&before, &result, &moved)?;
    leftovers.extend(mentions(&after, &result, &within, &from, &to));
    Ok(Plan { from, to, changes, leftovers, read: before.len() })
}

fn leftover(source: &Source, at: usize, message: String) -> Problem {
    Problem { file: source.path.clone(), place: Some(source.line_column(at)), severity: Severity::Warning, message }
}

/// Every file in a folder that can refer to others, with what it refers to.
fn scan(files: &Files, within: &Path) -> Vec<Scanned> {
    let all = files.list(within, true);
    let mut docs: Vec<(PathBuf, Options)> = vec![];
    let mut out = vec![];
    // How a Markdown file is read depends on the mkdocs.yml it belongs to, so those come first.
    for path in all.iter().filter(|p| read_as(p) == Some(ReadAs::MkDocs)) {
        let Ok(source) = files.read(path) else { continue };
        if let Some((references, folder, options)) = mkdocs::scan(&source) {
            docs.push((folder.clone(), options));
            out.push(Scanned { source, references, docs: Some(folder) });
        }
    }
    for path in &all {
        let kind = read_as(path);
        if matches!(kind, None | Some(ReadAs::MkDocs)) {
            continue;
        }
        let Ok(source) = files.read(path) else { continue };
        let references = match kind {
            Some(ReadAs::Markdown) => {
                let project = docs.iter().filter(|(d, _)| path.starts_with(d)).max_by_key(|(d, _)| d.components().count());
                let options = project.map_or_else(Options::github, |(_, o)| o.clone());
                markdown::read(&source.text, path, &options).references
            }
            Some(ReadAs::Frames) => plain::references(&source),
            _ => xmlfile::references(&source),
        };
        out.push(Scanned { source, references, docs: None });
    }
    out.sort_by(|a, b| a.source.path.cmp(&b.source.path));
    out
}

/// Does everything lead where it did?
fn check(before: &[Scanned], after: &[Scanned], moved: &dyn Fn(&Path) -> PathBuf) -> Result<()> {
    let wrong = |path: &Path| {
        error(format!("Nothing was changed: the links in {} wouldn't all have been right afterwards. This is a bug in Frames.", path.display()))
    };
    if before.len() != after.len() {
        return wrong(folder(&before[0].source.path));
    }
    for old in before {
        let path = moved(&old.source.path);
        let Some(new) = after.iter().find(|a| a.source.path == path) else { return wrong(&path) };
        if new.references.len() != old.references.len() {
            return wrong(&path);
        }
        for (o, n) in old.references.iter().zip(&new.references) {
            let wanted = match o.target(&old.source.path) {
                Target::Place { file, anchor } => Target::Place { file: moved(&file), anchor },
                other => other,
            };
            if o.written != Written::Unknown && n.target(&path) != wanted {
                return wrong(&path);
            }
        }
    }
    Ok(())
}

/// Places that still say the old name, outside of what Frames knows to be a reference: a plugin's settings, HTML in a
/// Markdown file, or just the text. Someone has to look at those.
fn mentions(files: &Files, scanned: &[Scanned], within: &Path, from: &Path, to: &Path) -> Vec<Problem> {
    const TEXT: [&str; 13] = ["md", "markdown", "dita", "ditamap", "xml", "dbk", "yml", "yaml", "toml", "json", "html", "ent", "ditaval"];
    let name = from.file_name().unwrap_or_default().to_string_lossy();
    let renamed = Some(name.as_ref()) != to.file_name().unwrap_or_default().to_str();
    let needle = if renamed { name.into_owned() } else { paths::relative(within, from).unwrap_or_default() };
    let mut out = vec![];
    for path in files.list(within, true) {
        if !TEXT.contains(&extension(&path).as_str()) {
            continue;
        }
        let Ok(source) = files.read(&path) else { continue };
        let known = scanned.iter().find(|s| s.source.path == path).map_or(&[][..], |s| &s.references);
        for (at, _) in source.text.match_indices(&needle) {
            let part_of_a_word = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
            let end = at + needle.len();
            if source.text[..at].ends_with(part_of_a_word) || source.text[end..].starts_with(part_of_a_word) {
                continue;
            }
            if !known.iter().any(|r| r.written != Written::Unknown && r.span.start <= at && end <= r.span.end) {
                out.push(leftover(&source, at, format!("This still says {needle}")));
            }
        }
    }
    out
}

impl Plan {
    /// Makes the changes. When one fails, those already made are undone.
    pub fn carry_out(&self) -> Result<()> {
        let mut done: Vec<&Change> = vec![];
        let result = self.changes.iter().try_for_each(|c| {
            write(&c.source.path, &c.source.bytes_with(&c.text))?;
            done.push(c);
            Ok(())
        });
        let result = result.and_then(|()| {
            std::fs::create_dir_all(folder(&self.to))?;
            // rename() replaces a file without a word
            if self.to.symlink_metadata().is_ok() {
                return Err(std::io::Error::other(format!("{} exists already", self.to.display())));
            }
            std::fs::rename(&self.from, &self.to)
        });
        let Err(e) = result else { return Ok(()) };
        let stuck: Vec<String> = done
            .iter()
            .filter(|c| write(&c.source.path, &c.source.bytes_with(&c.source.text)).is_err())
            .map(|c| c.source.path.display().to_string())
            .collect();
        Err(Error(if stuck.is_empty() {
            format!("Nothing was moved: {e}")
        } else {
            format!("Nothing was moved: {e}. These files were changed and couldn't be put back: {}", stuck.join(", "))
        }))
    }
}

/// Writes a file so that it's either the old one or the new one, whatever happens in between.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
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

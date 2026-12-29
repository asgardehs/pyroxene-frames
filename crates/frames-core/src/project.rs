//! An open project: its tree, its pages, and what is wrong with it. The same for every format.

use crate::doc::{Block, Inlines};
use crate::files::{Files, Source};
use crate::reference::{Reference, Role, Target, Written};
use crate::{doc, formats, paths};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Dita,
    DocBook,
    MkDocs,
    Markdown,
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Format::Dita => "DITA",
            Format::DocBook => "DocBook",
            Format::MkDocs => "MkDocs",
            Format::Markdown => "Markdown",
        })
    }
}

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub fn error<T>(message: impl Into<String>) -> Result<T> {
    Err(Error(message.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Something is broken: a link to nowhere, a file that isn't well-formed.
    Error,
    /// Probably not what was meant.
    Warning,
    /// The project is fine, but uses something Frames doesn't do yet, so what Frames shows isn't the whole of it.
    NotYet,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Problem {
    pub file: PathBuf,
    /// Counted from 1. None when it's about the whole file.
    pub place: Option<(usize, usize)>,
    pub severity: Severity,
    pub message: String,
}

/// An entry of the tree.
#[derive(Debug, Clone)]
pub struct Node {
    pub title: String,
    pub to: NodeTo,
    pub children: Vec<Node>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NodeTo {
    /// A page, by its number in [`Project::pages`], and a place on it.
    Page(usize, Option<String>),
    /// A heading that groups what is under it.
    Heading,
    External(String),
    /// A file that isn't a topic, such as a PDF.
    File(PathBuf),
    /// Something that should be a page but couldn't be read.
    Missing(PathBuf),
}

/// One page of the published result.
#[derive(Debug)]
pub struct Page {
    /// The file it starts in.
    pub file: PathBuf,
    pub title: Inlines,
    /// The title is one of the blocks already, as in Markdown.
    pub has_heading: bool,
    pub blocks: Vec<Block>,
    /// Where it goes in the website, with `/`.
    pub output: String,
}

/// Where a link's anchor ended up.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    /// None for a file that was read but isn't published.
    pub page: Option<usize>,
    /// The id on the page; empty for the page itself.
    pub id: String,
}

#[derive(Debug)]
pub struct Project {
    pub format: Format,
    /// The file that holds the tree. None for a folder of Markdown files without one.
    pub root: Option<PathBuf>,
    pub folder: PathBuf,
    /// The folder the website takes the place of: a page or image keeps its path under it.
    pub base: PathBuf,
    pub title: String,
    /// Such as `en-GB`, when the project says.
    pub language: Option<String>,
    pub tree: Vec<Node>,
    pub pages: Vec<Page>,
    /// Which page shows a file.
    pub page_of: HashMap<PathBuf, usize>,
    /// The anchors in each file that was read for them.
    pub anchors: HashMap<PathBuf, HashMap<String, Spot>>,
    /// Each file of the project with what it refers to.
    pub sources: Vec<(Rc<Source>, Vec<Reference>)>,
    /// Files with something in them that Frames doesn't read, so they may have more anchors than it knows of.
    pub partial: HashSet<PathBuf>,
    /// Files to publish whether or not a page mentions them.
    pub extra_files: Vec<PathBuf>,
    pub problems: Vec<Problem>,
}

impl Project {
    pub(crate) fn new(format: Format, root: Option<PathBuf>, folder: PathBuf) -> Self {
        Project {
            format,
            root,
            base: folder.clone(),
            folder,
            title: String::new(),
            language: None,
            tree: vec![],
            pages: vec![],
            page_of: HashMap::new(),
            anchors: HashMap::new(),
            sources: vec![],
            partial: HashSet::new(),
            extra_files: vec![],
            problems: vec![],
        }
    }

    /// Opens a project from its folder or from the file that holds its tree.
    pub fn open(path: &Path, files: &Files) -> Result<Project> {
        let path = absolute(path)?;
        let (format, root) = formats::detect(&path, files)?;
        let mut project = match format {
            Format::Dita => formats::dita::open(&root, files)?,
            Format::DocBook => formats::docbook::open(&root, files)?,
            Format::MkDocs => formats::mkdocs::open(&root, files)?,
            Format::Markdown => formats::plain::open(&root, files)?,
        };
        project.check_references(files);
        project.check_outputs();
        project.problems.sort();
        project.problems.dedup();
        Ok(project)
    }

    pub(crate) fn report(&mut self, source: &Source, at: usize, severity: Severity, message: impl Into<String>) {
        let place = Some(source.line_column(at));
        self.problems.push(Problem { file: source.path.clone(), place, severity, message: message.into() });
    }

    pub(crate) fn report_file(&mut self, file: &Path, severity: Severity, message: impl Into<String>) {
        self.problems.push(Problem { file: file.into(), place: None, severity, message: message.into() });
    }

    pub fn errors(&self) -> usize {
        self.problems.iter().filter(|p| p.severity == Severity::Error).count()
    }

    /// Not everything with an id is shown on its page. A link to what isn't goes to the page itself.
    pub(crate) fn settle_anchors(&mut self) {
        let shown: Vec<HashSet<&str>> = self.pages.iter().map(|p| doc::ids(&p.blocks)).collect();
        for spot in self.anchors.values_mut().flat_map(HashMap::values_mut) {
            if spot.page.is_some_and(|p| !shown[p].contains(spot.id.as_str())) {
                spot.id.clear();
            }
        }
    }

    /// Does everything the project's files refer to exist?
    fn check_references(&mut self, files: &Files) {
        let mut found = vec![];
        for (source, references) in &self.sources {
            for r in references {
                let Target::Place { file, anchor } = r.target(&source.path) else { continue };
                let shown = paths::relative(&self.folder, &file).unwrap_or_else(|| file.display().to_string());
                if !files.is_file(&file) {
                    // An entity's file only matters where the entity is used, and that's reported there.
                    if r.role == Role::OptionalInclude || matches!(r.written, Written::Entity(_)) {
                        continue;
                    }
                    // a link to a folder leaves it to the web server to pick a page
                    if !(files.is_dir(&file) && r.role == Role::Link) {
                        let message = format!("{} doesn't exist", if r.role == Role::Image { format!("The image {shown}") } else { shown });
                        found.push((source.clone(), r.span.start, Severity::Error, message));
                    }
                    continue;
                }
                let Some(anchors) = self.anchors.get(&file).filter(|_| r.role != Role::Text) else { continue };
                if let Some(a) = anchor.filter(|a| !anchors.contains_key(a)) {
                    let place = if file == source.path { "this file".to_string() } else { shown.clone() };
                    let (severity, message) = if self.partial.contains(&file) {
                        (Severity::Warning, format!("There's no #{a} in the parts of {place} that Frames can read"))
                    } else {
                        (Severity::Error, format!("There's no #{a} in {place}"))
                    };
                    found.push((source.clone(), r.span.start, severity, message));
                } else if r.role == Role::Link && !self.page_of.contains_key(&file) {
                    let message = format!("{shown} isn't in the project's tree, so this link won't work when it's published");
                    found.push((source.clone(), r.span.start, Severity::Warning, message));
                }
            }
        }
        for (source, at, severity, message) in found {
            self.report(&source, at, severity, message);
        }
    }

    /// Two pages can't be published to the same place, so the second gets another name.
    fn check_outputs(&mut self) {
        let mut taken: HashSet<String> = HashSet::new();
        let mut clashes = vec![];
        for page in &mut self.pages {
            if !taken.insert(page.output.to_lowercase()) {
                let wanted = page.output.clone();
                let stem = wanted.strip_suffix(".html").unwrap_or(&wanted);
                let free = (2..).map(|n| format!("{stem}-{n}.html")).find(|o| !taken.contains(&o.to_lowercase())).unwrap();
                taken.insert(free.to_lowercase());
                clashes.push((page.file.clone(), format!("Another page is already published as {wanted}, so this one becomes {free}")));
                page.output = free;
            }
        }
        for (file, message) in clashes {
            self.report_file(&file, Severity::Warning, message);
        }
    }
}

/// A path in full, without `..`. Links aren't followed, so messages show the paths people typed.
pub fn absolute(path: &Path) -> Result<PathBuf> {
    match std::path::absolute(path) {
        Ok(p) => Ok(paths::normalize(&p)),
        Err(e) => error(format!("{}: {e}", path.display())),
    }
}

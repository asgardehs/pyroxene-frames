//! Plain Markdown: a folder of files. The one format with no tree of its own, so a small `frames.toml` can hold it:
//!
//! ```toml
//! title = "Watering guide"
//! topics = [
//!   "index.md",
//!   { title = "Setting up", topics = ["pump.md", { file = "timer.md", title = "The timer" }] },
//!   { title = "Spare parts", url = "https://example.com" },
//! ]
//! ```
//!
//! Paths are relative to `frames.toml`. An entry can have a file and topics under it. Without `topics`, or without the
//! file at all, the tree is the folders as they are.

use crate::doc::plain;
use crate::files::{Files, Source};
use crate::formats::markdown::Options;
use crate::formats::{is_markdown, mkdocs};
use crate::paths::folder;
use crate::project::{Format, Node, NodeTo, Project, Result, Severity, error};
use crate::reference::{Reference, Role, Target, Written};
use std::path::{Path, PathBuf};
use toml::Spanned;
use toml::de::{DeTable, DeValue};

pub const FILE: &str = "frames.toml";

/// Opens a `frames.toml`, or a folder without one.
pub fn open(root: &Path, files: &Files) -> Result<Project> {
    if files.is_dir(root) {
        let mut project = Project::new(Format::Markdown, None, root.into());
        project.title = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
        add_folder(&mut project, files, root);
        return Ok(project);
    }
    let source = files.read(root).map_err(|e| crate::project::Error(format!("{}: {e}", root.display())))?;
    let table = match DeTable::parse(&source.text) {
        Ok(t) => t,
        Err(e) => {
            let (line, column) = source.line_column(e.span().map_or(0, |s| s.start));
            return error(format!("{}:{line}:{column}: {}", root.display(), e.message()));
        }
    };
    let base = folder(root).to_path_buf();
    let mut project = Project::new(Format::Markdown, Some(root.into()), base.clone());
    project.title = match table.get_ref().get("title").and_then(|t| t.get_ref().as_str()) {
        Some(title) => title.to_string(),
        None => base.file_name().unwrap_or_default().to_string_lossy().into_owned(),
    };
    match table.get_ref().get("topics") {
        Some(topics) => {
            let references = references_in(topics);
            // The files first: a title can come from the page, and an entry's place in the tree doesn't matter for that.
            for r in &references {
                if let Some(file) = r.file(root).filter(|f| files.is_file(f)) {
                    mkdocs::add_page(&mut project, files, &file, &base, &Options::github(), false);
                }
            }
            project.tree = nodes(&mut project, &source, topics);
            project.sources.push((source, references));
        }
        None => add_folder(&mut project, files, &base),
    }
    Ok(project)
}

fn add_folder(project: &mut Project, files: &Files, base: &Path) {
    let all = files.list(base, true);
    let mut pages: Vec<&PathBuf> = all.iter().filter(|p| is_markdown(p)).collect();
    mkdocs::sort_pages(&mut pages);
    for file in &pages {
        mkdocs::add_page(project, files, file, base, &Options::github(), false);
    }
    let pages: Vec<PathBuf> = pages.into_iter().cloned().collect();
    project.tree = mkdocs::folder_tree(project, &pages, base);
}

/// The files a `frames.toml` names.
pub fn references(source: &Source) -> Vec<Reference> {
    let Ok(table) = DeTable::parse(&source.text) else { return vec![] };
    table.get_ref().get("topics").map(references_in).unwrap_or_default()
}

fn references_in(value: &Spanned<DeValue>) -> Vec<Reference> {
    match value.get_ref() {
        DeValue::Array(items) => items.iter().flat_map(references_in).collect(),
        DeValue::String(file) => vec![reference(file, value.span())],
        DeValue::Table(t) => {
            let file = t.get("file").and_then(|f| Some(reference(f.get_ref().as_str()?, f.span())));
            file.into_iter().chain(t.get("topics").map(references_in).unwrap_or_default()).collect()
        }
        _ => vec![],
    }
}

fn reference(file: &str, span: std::ops::Range<usize>) -> Reference {
    Reference { role: Role::Tree, value: file.into(), span, written: Written::Toml, base: None }
}

fn nodes(project: &mut Project, source: &Source, topics: &Spanned<DeValue>) -> Vec<Node> {
    let Some(items) = topics.get_ref().as_array() else {
        project.report(source, topics.span().start, Severity::Error, "topics has to be a list");
        return vec![];
    };
    items.iter().filter_map(|item| node(project, source, item)).collect()
}

fn node(project: &mut Project, source: &Source, item: &Spanned<DeValue>) -> Option<Node> {
    let at = item.span().start;
    let table = match item.get_ref() {
        DeValue::String(file) => return Some(page_node(project, source, file, None, vec![])),
        DeValue::Table(t) => t,
        _ => {
            project.report(source, at, Severity::Error, "A topic is a file's path, or { title, file, url, topics }");
            return None;
        }
    };
    for (key, _) in table.iter() {
        if !["title", "file", "url", "topics"].contains(&key.get_ref().as_ref()) {
            let message = format!("A topic has no setting called {}: only title, file, url and topics", key.get_ref());
            project.report(source, key.span().start, Severity::Warning, message);
        }
    }
    let text = |key: &str| table.get(key).and_then(|v| v.get_ref().as_str()).map(str::to_string);
    let (title, url) = (text("title"), text("url"));
    let children = table.get("topics").map(|t| nodes(project, source, t)).unwrap_or_default();
    if let Some(file) = text("file") {
        return Some(page_node(project, source, &file, title, children));
    }
    let Some(title) = title.or(url.clone()) else {
        project.report(source, at, Severity::Error, "A topic needs a title or a file");
        return None;
    };
    Some(Node { title, to: url.map_or(NodeTo::Heading, NodeTo::External), children })
}

fn page_node(project: &Project, source: &Source, file: &str, title: Option<String>, children: Vec<Node>) -> Node {
    let path = match reference(file, 0..0).target(&source.path) {
        Target::Place { file, .. } => file,
        _ => PathBuf::from(file),
    };
    let page = project.page_of.get(&path).copied();
    let title = title.or(page.map(|p| plain(&project.pages[p].title))).unwrap_or_else(|| file.to_string());
    Node { title, to: page.map_or(NodeTo::Missing(path), |p| NodeTo::Page(p, None)), children }
}

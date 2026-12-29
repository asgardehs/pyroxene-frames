//! MkDocs: `mkdocs.yml` holds the tree (`nav`), and the pages are Markdown files in its `docs_dir`.
//!
//! What MkDocs itself does is followed. Its plugins and most Markdown extensions are Python programs, which Frames
//! doesn't run, so a project that uses them is told so.

use crate::doc::{Inline, plain};
use crate::files::{Files, Source};
use crate::formats::is_markdown;
use crate::formats::markdown::{self, HeadingIds, Options, capitalized};
use crate::paths::{self, folder};
use crate::project::{Format, Node, NodeTo, Page, Project, Result, Severity, Spot, error};
use crate::reference::{Reference, Role, Written};
use crate::yaml::{self, Kind, Yaml};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::path::{Path, PathBuf};

pub fn open(root: &Path, files: &Files) -> Result<Project> {
    let source = files.read(root).map_err(|e| crate::project::Error(format!("{}: {e}", root.display())))?;
    let config = match yaml::parse(&source.text) {
        Ok(Some(config @ Yaml { kind: Kind::Map(_), .. })) => config,
        Ok(_) => return error(format!("{} has no settings in it", root.display())),
        Err((at, message)) => {
            let (line, column) = source.line_column(at);
            return error(format!("{}:{line}:{column}: {message}", root.display()));
        }
    };
    let mut project = Project::new(Format::MkDocs, Some(root.into()), folder(root).into());
    project.title = config.get("site_name").and_then(Yaml::text).unwrap_or("Documentation").to_string();
    let theme = config.get("theme");
    let language = theme.and_then(|t| t.get("language").or(t.get("locale"))).and_then(Yaml::text);
    project.language = language.map(|l| l.replace('_', "-"));
    let docs = docs_folder(root, &config);
    project.base = docs.clone();
    if !files.is_dir(&docs) {
        return error(format!("{}: its docs folder, {}, doesn't exist", root.display(), docs.display()));
    }
    let options = options(&config);
    note_unsupported(&mut project, &source, &config);

    let excluded = excluded(&docs, &config);
    let is_excluded = |p: &Path| excluded.matched_path_or_any_parents(p, false).is_ignore();
    let all: Vec<PathBuf> = files.list(&docs, false).into_iter().filter(|p| !is_excluded(p)).collect();
    let mut pages: Vec<&PathBuf> = all.iter().filter(|p| is_markdown(p)).collect();
    // README.md is a folder's index page, unless there is an index.md
    pages.retain(|p| !(is_readme(p) && all.contains(&p.with_file_name("index.md"))));
    sort_pages(&mut pages);
    let folders = config.get("use_directory_urls").and_then(Yaml::text) != Some("false");
    for file in &pages {
        add_page(&mut project, files, file, &docs, &options, folders);
    }
    project.extra_files = all.iter().filter(|p| !is_markdown(p)).cloned().collect();

    let references = references(root, &config);
    match config.get("nav").filter(|n| !n.list().is_empty()) {
        Some(nav) => {
            project.tree = nav.list().iter().filter_map(|item| nav_node(&mut project, files, &source, &docs, item, None)).collect();
            for r in &references {
                let Some(file) = r.file(root) else { continue };
                if files.is_dir(&file) {
                    let message = format!("{} is a folder. MkDocs needs a plugin for that, which Frames doesn't run", r.value);
                    project.report(&source, r.span.start, Severity::NotYet, message);
                }
            }
        }
        None => project.tree = folder_tree(&project, &pages.iter().map(|p| p.to_path_buf()).collect::<Vec<_>>(), &docs),
    }
    let references = references.into_iter().filter(|r| !r.file(root).is_some_and(|f| files.is_dir(&f))).collect();
    project.sources.push((source, references));
    Ok(project)
}

fn docs_folder(root: &Path, config: &Yaml) -> PathBuf {
    let docs = config.get("docs_dir").and_then(Yaml::text).unwrap_or("docs");
    paths::normalize(&folder(root).join(docs))
}

/// The entries of `nav`, and nothing else in the file: other settings that name files are up to their plugins.
fn references(root: &Path, config: &Yaml) -> Vec<Reference> {
    fn add(item: &Yaml, docs: &Path, out: &mut Vec<Reference>) {
        match &item.kind {
            Kind::Text { value, quote, block: false } if !is_link(value) && !value.is_empty() => out.push(Reference {
                role: Role::Tree,
                value: value.clone(),
                span: if quote.is_some() { item.span.start + 1..item.span.end - 1 } else { item.span.clone() },
                written: Written::Yaml(*quote),
                base: Some(docs.into()),
            }),
            Kind::Text { .. } => {}
            Kind::List(items) => items.iter().for_each(|i| add(i, docs, out)),
            Kind::Map(entries) => entries.iter().for_each(|(_, v)| add(v, docs, out)),
        }
    }
    let mut out = vec![];
    if let Some(nav) = config.get("nav") {
        add(nav, &docs_folder(root, config), &mut out);
    }
    out
}

/// What `mkdocs.yml` refers to, and what a Markdown file in its docs folder has to be read with.
pub fn scan(source: &Source) -> Option<(Vec<Reference>, PathBuf, Options)> {
    let config = yaml::parse(&source.text).ok()??;
    Some((references(&source.path, &config), docs_folder(&source.path, &config), options(&config)))
}

fn is_link(value: &str) -> bool {
    paths::has_scheme(value) || value.starts_with('/')
}

fn is_readme(path: &Path) -> bool {
    path.file_name().is_some_and(|n| n == "README.md")
}

/// The `markdown_extensions`, each with where it's written. They can be a list or a map.
fn extensions(config: &Yaml) -> Vec<(&str, usize)> {
    let Some(value) = config.get("markdown_extensions") else { return vec![] };
    fn of(y: &Yaml) -> Vec<(&str, usize)> {
        match &y.kind {
            Kind::Text { value, .. } => vec![(value.as_str(), y.span.start)],
            Kind::Map(entries) => entries.iter().flat_map(|(k, _)| of(k)).collect(),
            Kind::List(items) => items.iter().flat_map(of).collect(),
        }
    }
    of(value)
}

fn options(config: &Yaml) -> Options {
    let names: Vec<&str> = extensions(config).into_iter().map(|(n, _)| n.trim_start_matches("markdown.extensions.")).collect();
    let on = |any: &[&str]| names.iter().any(|n| any.contains(n));
    let extra = on(&["extra", "pymdownx.extra"]);
    Options {
        heading_ids: HeadingIds::Python,
        admonitions: on(&["admonition"]),
        details: on(&["pymdownx.details"]),
        tabs: on(&["pymdownx.tabbed"]),
        attributes: extra || on(&["attr_list"]),
        tables: true,
        footnotes: extra || on(&["footnotes"]),
        definition_lists: extra || on(&["def_list"]),
        strikethrough: on(&["pymdownx.tilde"]),
        task_lists: on(&["pymdownx.tasklist"]),
        alerts: on(&["callouts", "github-callouts", "markdown_callouts"]),
    }
}

/// Extensions that Frames does the work of, or that only change how the result looks.
const SUPPORTED: [&str; 23] = [
    "admonition", "attr_list", "callouts", "codehilite", "def_list", "extra", "fenced_code", "footnotes",
    "github-callouts", "markdown_callouts", "meta", "pymdownx.details", "pymdownx.extra", "pymdownx.highlight",
    "pymdownx.superfences", "pymdownx.tabbed", "pymdownx.tasklist", "pymdownx.tilde", "sane_lists", "smarty", "tables",
    "toc", "pymdownx.betterem",
];

fn note_unsupported(project: &mut Project, source: &Source, config: &Yaml) {
    for (name, at) in extensions(config) {
        if !SUPPORTED.contains(&name.trim_start_matches("markdown.extensions.")) {
            let message = format!("The Markdown extension {name} isn't supported: what it adds is shown as it's written");
            project.report(source, at, Severity::NotYet, message);
        }
    }
    let plugins = config.get("plugins").map(|p| match &p.kind {
        Kind::List(items) => items.iter().map(|i| match &i.kind {
            Kind::Map(entries) if !entries.is_empty() => &entries[0].0,
            _ => i,
        }).collect(),
        Kind::Map(entries) => entries.iter().map(|(k, _)| k).collect(),
        Kind::Text { .. } => vec![],
    });
    for plugin in plugins.unwrap_or_default() {
        if let Some(name) = plugin.text().filter(|n| *n != "search") {
            let message = format!("Frames doesn't run MkDocs plugins, so what {name} does is missing");
            project.report(source, plugin.span.start, Severity::NotYet, message);
        }
    }
    for key in ["INHERIT", "hooks"] {
        if let Some(y) = config.get(key) {
            project.report(source, y.span.start, Severity::NotYet, format!("{key} isn't supported, so its settings are missing"));
        }
    }
}

/// `exclude_docs`, written like a .gitignore, after MkDocs' own two rules.
fn excluded(docs: &Path, config: &Yaml) -> Gitignore {
    let mut rules = GitignoreBuilder::new(docs);
    let own = config.get("exclude_docs").and_then(Yaml::text).unwrap_or("");
    for line in [".*", "/templates/"].into_iter().chain(own.lines()) {
        // a line that isn't a rule is left out, as Git does
        let _ = rules.add_line(None, line);
    }
    rules.build().unwrap_or_else(|_| Gitignore::empty())
}

fn nav_node(project: &mut Project, files: &Files, source: &Source, docs: &Path, item: &Yaml, title: Option<&str>) -> Option<Node> {
    match &item.kind {
        Kind::Text { value, .. } if is_link(value) => {
            let title = title.unwrap_or(value).to_string();
            Some(Node { title, to: NodeTo::External(value.clone()), children: vec![] })
        }
        Kind::Text { value, .. } => {
            let file = paths::normalize(&docs.join(value));
            let page = project.page_of.get(&file).copied();
            let title = title.map(str::to_string).or(page.map(|p| plain(&project.pages[p].title)));
            let title = title.unwrap_or_else(|| value.clone());
            let to = match page {
                Some(p) => NodeTo::Page(p, None),
                None if files.is_dir(&file) => NodeTo::Heading,
                None => NodeTo::Missing(file),
            };
            Some(Node { title, to, children: vec![] })
        }
        Kind::Map(entries) if entries.len() == 1 => {
            nav_node(project, files, source, docs, &entries[0].1, entries[0].0.text())
        }
        Kind::List(items) => {
            let children = items.iter().filter_map(|i| nav_node(project, files, source, docs, i, None)).collect();
            Some(Node { title: title.unwrap_or("").to_string(), to: NodeTo::Heading, children })
        }
        Kind::Map(_) => {
            project.report(source, item.span.start, Severity::Error, "Each entry of nav can have only one title");
            None
        }
    }
}

/// A folder's index page first, then its other pages, then the folders in it: the order MkDocs uses.
pub fn sort_pages(pages: &mut [&PathBuf]) {
    let key = |p: &Path| {
        let mut parts: Vec<(u8, String)> = folder(p).components().map(|c| (2, c.as_os_str().to_string_lossy().into())).collect();
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        parts.push((if is_index(p) { 0 } else { 1 }, name));
        parts
    };
    pages.sort_by_cached_key(|p| key(p));
}

pub fn is_index(path: &Path) -> bool {
    path.file_stem().is_some_and(|s| s == "index" || s == "README")
}

/// The tree when nobody wrote one: the folders and files as they are. The pages have to be sorted already.
pub fn folder_tree(project: &Project, pages: &[PathBuf], base: &Path) -> Vec<Node> {
    let mut tree: Vec<Node> = vec![];
    for file in pages {
        let Some(&page) = project.page_of.get(file) else { continue };
        let mut level = &mut tree;
        for part in folder(file).strip_prefix(base).unwrap_or(Path::new("")).components() {
            let title = words(&part.as_os_str().to_string_lossy());
            let same = level.last().is_some_and(|n| n.to == NodeTo::Heading && n.title == title);
            if !same {
                level.push(Node { title, to: NodeTo::Heading, children: vec![] });
            }
            level = &mut level.last_mut().unwrap().children;
        }
        level.push(Node { title: plain(&project.pages[page].title), to: NodeTo::Page(page, None), children: vec![] });
    }
    tree
}

/// A file's name as a title.
fn words(name: &str) -> String {
    let name = name.replace(['-', '_'], " ");
    if name.to_lowercase() == name { capitalized(&name) } else { name }
}

/// Reads one Markdown file and adds its page.
pub fn add_page(project: &mut Project, files: &Files, file: &Path, base: &Path, options: &Options, folders: bool) {
    if project.page_of.contains_key(file) {
        return;
    }
    let source = match files.read(file) {
        Ok(s) => s,
        Err(e) => return project.report_file(file, Severity::Error, capitalized(&e.to_string())),
    };
    let topic = markdown::read(&source.text, file, options);
    let page = project.pages.len();
    let spot = |id: &String| (id.clone(), Spot { page: Some(page), id: id.clone() });
    project.anchors.insert(file.into(), topic.anchors.iter().map(spot).collect());
    project.page_of.insert(file.into(), page);

    let path = paths::relative(base, &folder(file).join(file.file_stem().unwrap_or_default())).unwrap_or_default();
    let output = match path.rsplit_once('/').map_or(("", path.as_str()), |(d, n)| (&path[..d.len() + 1], n)) {
        (dir, "index" | "README") => format!("{dir}index.html"),
        (dir, name) if folders => format!("{dir}{name}/index.html"),
        (dir, name) => format!("{dir}{name}.html"),
    };
    let named = file.file_stem().unwrap_or_default().to_string_lossy();
    let title = topic.title.unwrap_or_else(|| {
        let name = match output.as_str() {
            "index.html" => "Home".to_string(),
            _ if is_index(file) => "Index".to_string(),
            _ => words(&named),
        };
        vec![Inline::Text(name)]
    });
    // what pymdownx.snippets, mkdocstrings and mkdocs-click put in a page
    if options.heading_ids == HeadingIds::Python && source.text.lines().any(|l| l.contains("--8<--") || l.trim_start().starts_with("::: ")) {
        project.partial.insert(file.into());
    }
    let has_heading = topic.has_heading;
    project.pages.push(Page { file: file.into(), title, has_heading, blocks: topic.blocks, output });
    project.sources.push((source, topic.references));
}

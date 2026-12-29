//! Publishing a project as a website: plain HTML files that open straight from a folder, with no server and no script.

use crate::doc::*;
use crate::files::Files;
use crate::paths::{self, folder, percent_encode};
use crate::project::{Error, Node, NodeTo, Project, Result, absolute, error};
use crate::reference::{Reference, Role, Target, Written};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

/// Lists the files Frames put in the folder, so that it only ever removes its own.
const LIST: &str = ".frames-site";
/// The style sheet of every page, and where it goes.
pub const STYLE: &str = "_frames/style.css";
pub const STYLE_SHEET: &str = include_str!("site.css");

pub struct Built {
    pub pages: usize,
    pub files: usize,
}

/// Writes the website into a folder, which has to be new, empty, or one Frames made before.
pub fn build(project: &Project, files: &Files, out: &Path) -> Result<Built> {
    let out = absolute(out)?;
    if project.folder.starts_with(&out) || project.base.starts_with(&out) {
        return error(format!("{} has the project in it, so the website can't go there", out.display()));
    }
    let failed = |path: &Path| {
        let path = path.display().to_string();
        move |e: std::io::Error| Error(format!("{path}: {e}"))
    };
    let list = out.join(LIST);
    let old = match std::fs::read_to_string(&list) {
        Ok(text) => text,
        Err(_) if std::fs::read_dir(&out).is_ok_and(|mut d| d.next().is_some()) => {
            return error(format!("{} has files in it that Frames didn't make. Choose another folder, or empty it.", out.display()));
        }
        Err(_) => String::new(),
    };

    let mut site = Site::new(project, files);
    let mut written: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (i, page) in project.pages.iter().enumerate() {
        written.insert(page.output.clone(), site.page(i).into_bytes());
    }
    if !written.keys().any(|k| k.eq_ignore_ascii_case("index.html")) {
        written.insert("index.html".into(), site.front_page().into_bytes());
    }
    written.insert(STYLE.into(), STYLE_SHEET.into());
    for file in &project.extra_files {
        site.copy(file);
    }

    for name in old.lines().skip(1) {
        let path = Path::new(name);
        if path.components().all(|c| matches!(c, Component::Normal(_))) {
            let _ = std::fs::remove_file(out.join(path));
        }
    }
    let mut names = String::from("Files made by Pyroxene Frames. They are replaced when the website is built again.\n");
    for name in written.keys().chain(site.copies.values()) {
        names += &format!("{name}\n");
    }
    std::fs::create_dir_all(&out).map_err(failed(&out))?;
    std::fs::write(&list, names).map_err(failed(&list))?;
    for (name, bytes) in &written {
        let path = out.join(name);
        std::fs::create_dir_all(folder(&path)).map_err(failed(&path))?;
        std::fs::write(&path, bytes).map_err(failed(&path))?;
    }
    for (from, name) in &site.copies {
        let path = out.join(name);
        std::fs::create_dir_all(folder(&path)).map_err(failed(&path))?;
        std::fs::copy(from, &path).map_err(failed(from))?;
    }
    Ok(Built { pages: project.pages.len(), files: site.copies.len() })
}

/// One page as [`build`] would write it, and the other files it can show, by the names it uses for them.
pub fn page(project: &Project, files: &Files, number: usize) -> (String, BTreeMap<String, PathBuf>) {
    let mut site = Site::new(project, files);
    let html = site.page(number);
    (html, site.copies.into_iter().map(|(file, name)| (name, file)).collect())
}

struct Site<'a> {
    project: &'a Project,
    files: &'a Files,
    /// The files to copy, and where to.
    copies: BTreeMap<PathBuf, String>,
    taken: HashSet<String>,
    /// The pages in the order of the tree.
    order: Vec<usize>,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// How to get from one page to another file of the website.
fn between(from: &str, to: &str) -> String {
    let path = paths::relative(folder(Path::new(from)), Path::new(to)).unwrap_or_default();
    escape(&percent_encode(&path))
}

impl<'a> Site<'a> {
    fn new(project: &'a Project, files: &'a Files) -> Self {
        fn add(nodes: &[Node], out: &mut Vec<usize>) {
            for n in nodes {
                if let NodeTo::Page(p, _) = n.to
                    && !out.contains(&p)
                {
                    out.push(p);
                }
                add(&n.children, out);
            }
        }
        let mut order = vec![];
        // a front page that isn't in the tree still comes first
        order.extend(project.pages.iter().position(|p| p.output == "index.html"));
        add(&project.tree, &mut order);
        let taken = project.pages.iter().map(|p| p.output.to_lowercase()).chain([LIST.into(), "index.html".into()]).collect();
        let mut site = Site { project, files, copies: BTreeMap::new(), taken, order };
        site.copy_tree(&project.tree);
        site
    }

    /// The files that are entries of the tree themselves.
    fn copy_tree(&mut self, nodes: &[Node]) {
        for n in nodes {
            if let NodeTo::File(file) = &n.to {
                self.copy(file);
            }
            self.copy_tree(&n.children);
        }
    }

    /// Where a file that isn't a page goes. It keeps its place beside the pages when it can.
    fn copy(&mut self, file: &Path) -> String {
        if let Some(name) = self.copies.get(file) {
            return name.clone();
        }
        let inside = file.strip_prefix(&self.project.base).ok().and_then(|_| paths::relative(&self.project.base, file));
        let plain = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let more = (1..).map(|n| if n == 1 { format!("_files/{plain}") } else { format!("_files/{n}/{plain}") });
        let name = inside.into_iter().chain(more).find(|n| !self.taken.contains(&n.to_lowercase())).unwrap();
        self.taken.insert(name.to_lowercase());
        self.copies.insert(file.into(), name.clone());
        name
    }

    /// The address of a link's target, seen from a page. None when it leads nowhere.
    fn address(&mut self, page: usize, to: &Target) -> Option<String> {
        let from = &self.project.pages[page].output;
        let (file, anchor) = match to {
            Target::External(address) => return Some(escape(address)),
            Target::Broken(_) => return None,
            Target::Place { file, anchor } => (file, anchor),
        };
        let spot = anchor.as_ref().and_then(|a| self.project.anchors.get(file)?.get(a));
        let to = spot.map_or_else(|| self.project.page_of.get(file).copied(), |s| s.page);
        if let Some(to) = to {
            let id = spot.map(|s| s.id.as_str()).or(anchor.as_deref()).filter(|i| !i.is_empty());
            let id = id.map(|i| format!("#{}", escape(&percent_encode(i)))).unwrap_or_default();
            let path = if to == page && !id.is_empty() { String::new() } else { between(from, &self.project.pages[to].output) };
            return Some(path + &id);
        }
        // a topic that was left out of the tree isn't published by the back door
        if self.project.anchors.contains_key(file) || crate::formats::is_markdown(file) || !self.files.is_file(file) {
            return None;
        }
        let name = self.copy(file);
        let fragment = anchor.as_ref().map(|a| format!("#{}", escape(&percent_encode(a)))).unwrap_or_default();
        Some(between(from, &name) + &fragment)
    }

    fn page(&mut self, number: usize) -> String {
        let project = self.project;
        let page = &project.pages[number];
        let mut w = Writer { site: self, page: number, out: String::new(), footnotes: vec![] };
        if !page.has_heading {
            w.out += "<h1>";
            w.inlines(&page.title);
            w.out += "</h1>\n";
        }
        w.blocks(&page.blocks);
        if page.blocks.is_empty() || page.output == "index.html" && !project.tree.iter().any(|n| matches!(n.to, NodeTo::Page(p, _) if p == number)) {
            let inside = find(&project.tree, number).map_or(&project.tree[..], |n| &n.children[..]);
            w.out += &w.site.contents(inside, &page.output, None);
        }
        w.write_footnotes();
        let body = w.out;
        let title = plain(&page.title);
        self.frame(&page.output, Some(number), &title, &body)
    }

    /// For a project that has no page to start on.
    fn front_page(&mut self) -> String {
        let list = self.contents(&self.project.tree, "index.html", None);
        let title = &self.project.title;
        self.frame("index.html", None, title, &format!("<h1>{}</h1>\n{list}", escape(title)))
    }

    /// The tree as a list of links.
    fn contents(&self, nodes: &[Node], from: &str, current: Option<usize>) -> String {
        let mut out = String::new();
        for n in nodes {
            // sections of the page they're under are listed on the page itself
            let children: Vec<Node> = n.children.iter().filter(|c| match (&n.to, &c.to) {
                (NodeTo::Page(a, _), NodeTo::Page(b, Some(_))) => a != b,
                _ => true,
            }).cloned().collect();
            let title = escape(&n.title);
            let entry = match &n.to {
                NodeTo::Page(p, id) => {
                    let id = id.as_ref().map(|i| format!("#{}", escape(&percent_encode(i)))).unwrap_or_default();
                    let here = if current == Some(*p) && id.is_empty() { " aria-current=\"page\"" } else { "" };
                    format!("<a href=\"{}{id}\"{here}>{title}</a>", between(from, &self.project.pages[*p].output))
                }
                NodeTo::External(address) => format!("<a href=\"{}\">{title}</a>", escape(address)),
                NodeTo::File(file) => format!("<a href=\"{}\">{title}</a>", between(from, &self.copies[file])),
                NodeTo::Heading => format!("<span>{title}</span>"),
                NodeTo::Missing(_) => format!("<span class=\"broken\">{title}</span>"),
            };
            let _ = writeln!(out, "<li>{entry}{}</li>", self.contents(&children, from, current));
        }
        if out.is_empty() { out } else { format!("<ul>\n{out}</ul>") }
    }

    /// Everything around a page.
    fn frame(&self, output: &str, page: Option<usize>, title: &str, body: &str) -> String {
        let project = &self.project;
        let name = escape(&project.title);
        let title = if title == project.title || title.is_empty() { name.clone() } else { format!("{} – {name}", escape(title)) };
        let language = project.language.as_ref().map(|l| format!(" lang=\"{}\"", escape(l))).unwrap_or_default();
        let nav = self.contents(&project.tree, output, page);
        let at = page.and_then(|p| self.order.iter().position(|&o| o == p));
        let step = |to: Option<&usize>, rel: &str, word: &str| {
            let to = &project.pages[*to?];
            let title = escape(&plain(&to.title));
            Some(format!("<a rel=\"{rel}\" href=\"{}\"><small>{word}</small>{title}</a>", between(output, &to.output)))
        };
        let before = at.and_then(|i| step(self.order.get(i.checked_sub(1)?), "prev", "Previous")).unwrap_or_default();
        let after = at.and_then(|i| step(self.order.get(i + 1), "next", "Next")).unwrap_or_default();
        let style = between(output, STYLE);
        let home = between(output, "index.html");
        format!(
            "<!doctype html>\n<html{language}>\n<head>\n<meta charset=\"utf-8\">\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
             <meta name=\"generator\" content=\"Pyroxene Frames\">\n<title>{title}</title>\n\
             <link rel=\"stylesheet\" href=\"{style}\">\n</head>\n<body>\n\
             <a class=\"skip\" href=\"#frames-content\">Skip to the content</a>\n\
             <header><a href=\"{home}\">{name}</a></header>\n<div class=\"columns\">\n\
             <nav aria-label=\"Contents\"><details open><summary>Contents</summary>\n{nav}\n</details></nav>\n\
             <main id=\"frames-content\">\n{body}\n<nav class=\"steps\" aria-label=\"Pages\">{before}{after}</nav>\n</main>\n</div>\n</body>\n</html>\n"
        )
    }
}

fn find(nodes: &[Node], page: usize) -> Option<&Node> {
    nodes.iter().find_map(|n| match n.to {
        NodeTo::Page(p, None) if p == page => Some(n),
        _ => find(&n.children, page),
    })
}

/// Writes one page's content.
struct Writer<'s, 'a> {
    site: &'s mut Site<'a>,
    page: usize,
    out: String,
    footnotes: Vec<Vec<Block>>,
}

fn id_attribute(id: &Option<String>) -> String {
    id.as_ref().map(|i| format!(" id=\"{}\"", escape(i))).unwrap_or_default()
}

impl Writer<'_, '_> {
    fn blocks(&mut self, blocks: &[Block]) {
        blocks.iter().for_each(|b| self.block(b));
    }

    /// The content of a list item or a table cell: a single paragraph goes without its <p>.
    fn tight(&mut self, blocks: &[Block]) {
        match blocks {
            [Block { id: None, kind: BlockKind::Para(line) }] => self.inlines(line),
            [Block { id: None, kind: BlockKind::Para(line) }, Block { kind: BlockKind::List { .. }, .. }] => {
                self.inlines(line);
                self.block(&blocks[1]);
            }
            _ => self.blocks(blocks),
        }
    }

    fn wrapped(&mut self, tag: &str, id: &Option<String>, line: &[Inline]) {
        let _ = write!(self.out, "<{tag}{}>", id_attribute(id));
        self.inlines(line);
        let _ = writeln!(self.out, "</{}>", tag.split(' ').next().unwrap_or(tag));
    }

    fn block(&mut self, block: &Block) {
        let id = id_attribute(&block.id);
        match &block.kind {
            BlockKind::Heading(level, line) => self.wrapped(&format!("h{}", (*level).clamp(1, 6)), &block.id, line),
            BlockKind::Para(line) => self.wrapped("p", &block.id, line),
            BlockKind::List { start, items } => {
                let tag = if start.is_some() { "ol" } else { "ul" };
                let from = start.filter(|s| *s != 1).map(|s| format!(" start=\"{s}\"")).unwrap_or_default();
                let _ = writeln!(self.out, "<{tag}{id}{from}>");
                for item in items {
                    let _ = write!(self.out, "<li{}>", id_attribute(&item.id));
                    if let Some(on) = item.checked {
                        let checked = if on { " checked" } else { "" };
                        let _ = write!(self.out, "<input type=\"checkbox\" disabled{checked}> ");
                    }
                    self.tight(&item.body);
                    self.out += "</li>\n";
                }
                let _ = writeln!(self.out, "</{tag}>");
            }
            BlockKind::Definitions(list) => {
                let _ = writeln!(self.out, "<dl{id}>");
                for d in list {
                    for (i, term) in d.terms.iter().enumerate() {
                        self.wrapped("dt", if i == 0 { &d.id } else { &None }, term);
                    }
                    self.out += "<dd>";
                    self.tight(&d.body);
                    self.out += "</dd>\n";
                }
                self.out += "</dl>\n";
            }
            BlockKind::Code { language, text } => {
                let class = language.as_ref().map(|l| format!(" class=\"language-{}\"", escape(l))).unwrap_or_default();
                let _ = write!(self.out, "<pre{id} tabindex=\"0\"><code{class}>");
                self.inlines(text);
                self.out += "</code></pre>\n";
            }
            BlockKind::Quote(body) => self.around("blockquote", &id, body),
            BlockKind::Group(body) if block.id.is_some() => self.around("div", &id, body),
            BlockKind::Group(body) => self.blocks(body),
            BlockKind::Admonition { kind, title, body } => {
                let _ = writeln!(self.out, "<div class=\"note {}\"{id} role=\"note\">", escape(kind));
                if let Some(title) = title {
                    self.wrapped("p class=\"note-title\"", &None, title);
                }
                self.blocks(body);
                self.out += "</div>\n";
            }
            BlockKind::Figure { title, body } => {
                let _ = writeln!(self.out, "<figure{id}>");
                self.blocks(body);
                if let Some(title) = title {
                    self.wrapped("figcaption", &None, title);
                }
                self.out += "</figure>\n";
            }
            BlockKind::Tabs(tabs) => {
                for (title, body) in tabs {
                    self.out += "<section class=\"tab\">\n";
                    self.wrapped("p class=\"tab-title\"", &None, title);
                    self.blocks(body);
                    self.out += "</section>\n";
                }
            }
            BlockKind::Table { title, head, body } => {
                let _ = writeln!(self.out, "<div class=\"table\"{id} tabindex=\"0\"><table>");
                if let Some(title) = title {
                    self.wrapped("caption", &None, title);
                }
                for (tag, rows) in [("thead", head), ("tbody", body)] {
                    if !rows.is_empty() {
                        let _ = writeln!(self.out, "<{tag}>");
                        rows.iter().for_each(|r| self.row(r));
                        let _ = writeln!(self.out, "</{tag}>");
                    }
                }
                self.out += "</table></div>\n";
            }
            BlockKind::Rule => self.out += "<hr>\n",
            BlockKind::Html(html) => self.html(html),
        }
    }

    fn around(&mut self, tag: &str, id: &str, body: &[Block]) {
        let _ = writeln!(self.out, "<{tag}{id}>");
        self.blocks(body);
        let _ = writeln!(self.out, "</{tag}>");
    }

    fn row(&mut self, row: &Row) {
        self.out += "<tr>";
        for cell in row {
            let tag = if cell.header { "th" } else { "td" };
            let _ = write!(self.out, "<{tag}");
            for (name, n) in [("colspan", cell.columns), ("rowspan", cell.rows)] {
                if n > 1 {
                    let _ = write!(self.out, " {name}=\"{n}\"");
                }
            }
            if let Some(align) = cell.align {
                let _ = write!(self.out, " style=\"text-align: {align}\"");
            }
            self.out += ">";
            self.tight(&cell.body);
            let _ = write!(self.out, "</{tag}>");
        }
        self.out += "</tr>\n";
    }

    /// HTML goes in as it is. The files it shows have to come along.
    fn html(&mut self, html: &str) {
        for mark in ["src=\"", "src='", "href=\"", "href='"] {
            for (i, _) in html.match_indices(mark) {
                let rest = &html[i + mark.len()..];
                let Some(end) = rest.find(['"', '\'']) else { continue };
                let written = Written::Unknown;
                let r = Reference { role: Role::Image, value: rest[..end].into(), span: 0..0, written, base: None };
                if let Some(file) = r.file(&self.site.project.pages[self.page].file)
                    && self.site.files.is_file(&file)
                    && !self.site.project.anchors.contains_key(&file)
                    && !crate::formats::is_markdown(&file)
                {
                    self.site.copy(&file);
                }
            }
        }
        self.out += html;
    }

    fn inlines(&mut self, line: &[Inline]) {
        line.iter().for_each(|i| self.inline(i));
    }

    fn inline(&mut self, inline: &Inline) {
        match inline {
            Inline::Text(t) => self.out += &escape(t),
            Inline::Break => self.out += "<br>\n",
            Inline::Html(html) => self.html(html),
            Inline::Anchor(id) => {
                let _ = write!(self.out, "<a id=\"{}\"></a>", escape(id));
            }
            Inline::Styled(style, body) => {
                let tag = match style {
                    Style::Emphasis => "em",
                    Style::Strong => "strong",
                    Style::Code => "code",
                    Style::Strike => "s",
                    Style::Underline => "u",
                    Style::Subscript => "sub",
                    Style::Superscript => "sup",
                    Style::Interface => "b",
                    Style::Key => "kbd",
                    Style::Placeholder => "var",
                    Style::Quote => "q",
                    Style::Cite => "cite",
                };
                let _ = write!(self.out, "<{tag}>");
                self.inlines(body);
                let _ = write!(self.out, "</{tag}>");
            }
            Inline::Link { to, body } => match self.site.address(self.page, to) {
                Some(address) => {
                    let _ = write!(self.out, "<a href=\"{address}\">");
                    self.inlines(body);
                    self.out += "</a>";
                }
                None => {
                    self.out += "<span class=\"broken\" title=\"This link leads nowhere\">";
                    self.inlines(body);
                    self.out += "</span>";
                }
            },
            Inline::Image { to, alt } => match self.site.address(self.page, to) {
                Some(address) => {
                    let _ = write!(self.out, "<img src=\"{address}\" alt=\"{}\">", escape(alt));
                }
                None => {
                    let what = if alt.is_empty() { "Missing image".to_string() } else { format!("Missing image: {alt}") };
                    let _ = write!(self.out, "<span class=\"broken\">{}</span>", escape(&what));
                }
            },
            Inline::Footnote(body) => {
                self.footnotes.push(body.clone());
                let n = self.footnotes.len();
                let _ = write!(self.out, "<sup id=\"fnref-{n}\"><a href=\"#fn-{n}\" aria-label=\"Footnote {n}\">{n}</a></sup>");
            }
        }
    }

    fn write_footnotes(&mut self) {
        if self.footnotes.is_empty() {
            return;
        }
        self.out += "<section class=\"footnotes\" aria-label=\"Footnotes\"><ol>\n";
        let mut n = 0;
        // a footnote can have one of its own
        while let Some(body) = self.footnotes.get(n).cloned() {
            n += 1;
            let _ = write!(self.out, "<li id=\"fn-{n}\">");
            self.tight(&body);
            let _ = writeln!(self.out, " <a href=\"#fnref-{n}\" aria-label=\"Back to the text\">↩</a></li>");
        }
        self.out += "</ol></section>\n";
    }
}

//! DocBook 5, and DocBook 4 as far as it's the same: a book or article, in one file or put together from several with
//! XInclude or entities.
//!
//! DocBook has no separate map. The tree is the document's own structure, so each chapter (or whatever else stands at
//! that level) becomes a page, and its sections are entries under it.

use crate::doc::*;
use crate::files::Files;
use crate::formats::markdown::capitalized;
use crate::formats::schemas;
use crate::formats::xmlfile::{
    Content, DOCBOOK, El, Key, Loader, Render, Vocabulary, id_of, references_in, target_of, xlink_href,
};
use crate::paths::folder;
use crate::project::{Format, Node, NodeTo, Page, Project, Result, Severity, Spot, error};
use crate::reference::Target;
use crate::xml;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// The elements that get a page of their own, when they aren't inside another one that has.
const PAGES: [&str; 18] = [
    "set", "book", "part", "preface", "chapter", "appendix", "article", "reference", "refentry", "glossary", "bibliography",
    "dedication", "colophon", "acknowledgements", "topic", "partintro", "index", "toc",
];
/// Those that hold other pages.
const HOLDERS: [&str; 4] = ["set", "book", "part", "reference"];
const SECTIONS: [&str; 9] = ["section", "sect1", "sect2", "sect3", "sect4", "sect5", "simplesect", "refsect1", "refsection"];

/// Is this a whole document, and not a chapter that belongs in one?
pub fn is_document(text: &str) -> bool {
    let doc = xml::parse(text);
    let name = doc.root().map(|r| xml::split_name(doc.nodes[r].name()).1.to_string());
    name.is_some_and(|n| matches!(n.as_str(), "set" | "book" | "article"))
}

pub fn open(root: &Path, files: &Files) -> Result<Project> {
    let mut loader = Loader::new(files);
    let Some(top) = loader.root(root) else {
        return error(format!("{} can't be read as XML", root.display()));
    };
    let project = Project::new(Format::DocBook, Some(root.into()), folder(root).into());
    let checked = schemas::docbook_schema(&top.file, &loader).is_ok();
    let mut d = DocBook {
        checked,
        loader,
        project,
        pages: vec![],
        page_ids: HashMap::new(),
        ids: HashMap::new(),
        unknown: HashSet::new(),
        titles: 0,
    };
    if top.name() == "assembly" {
        return error(format!("{} is a DocBook assembly, which Frames can't open yet", root.display()));
    }
    d.project.language = top.filled("xml:lang").or(top.filled("lang"));
    let mut tree = vec![];
    d.place(&top, None, &mut tree);
    // the document itself is the front page, not an entry
    d.project.tree = match tree.len() {
        1 => tree.remove(0).children,
        _ => tree,
    };
    d.project.title = d.title(&top).map(|t| plain(&t)).filter(|t| !t.is_empty()).unwrap_or_else(|| {
        root.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    });
    d.render_pages();
    d.project.settle_anchors();
    d.finish();
    Ok(d.project)
}

struct DocBook<'a> {
    /// It has a schema, which says where a title is needed.
    checked: bool,
    loader: Loader<'a>,
    project: Project,
    pages: Vec<El>,
    /// The page each page element became, and the ids given to sections that have none.
    page_ids: HashMap<Key, String>,
    ids: HashMap<String, El>,
    unknown: HashSet<String>,
    titles: usize,
}

impl DocBook<'_> {
    /// Gives an element and everything in it a page, and adds the entries for the tree.
    fn place(&mut self, el: &El, page: Option<usize>, out: &mut Vec<Node>) {
        let own_page = PAGES.contains(&el.name())
            && !matches!(el.name(), "index" | "toc" | "partintro")
            && page.is_none_or(|p| HOLDERS.contains(&self.pages[p].name()));
        let section = !own_page && (SECTIONS.contains(&el.name()) || (page.is_some() && matches!(el.name(), "glossary" | "bibliography")));
        let page = if own_page { self.add_page(el) } else { page.unwrap_or(0) };
        let id = id_of(el);
        if let Some(id) = &id {
            let spot = Spot { page: Some(page), id: if own_page { String::new() } else { id.clone() } };
            if self.ids.insert(id.clone(), el.clone()).is_some() {
                self.loader.report(el, Severity::Error, format!("Another element has the id {id} too"));
            }
            self.project.anchors.entry(el.path().into()).or_default().insert(id.clone(), spot);
        }
        self.project.page_of.entry(el.path().into()).or_insert(page);
        let mut node = None;
        if own_page || section {
            let anchor = section.then(|| {
                let id = id.unwrap_or_else(|| format!("section-{}", self.page_ids.len() + 1));
                self.page_ids.insert(el.key(), id.clone());
                id
            });
            let title = self.title(el).map(|t| plain(&t)).filter(|t| !t.is_empty());
            // these are usually left without one, because their name says it
            const PLAIN: [&str; 6] = ["glossary", "bibliography", "dedication", "colophon", "acknowledgements", "preface"];
            if title.is_none() && !self.checked && !PLAIN.contains(&el.name()) {
                self.loader.report(el, Severity::Warning, format!("This {} has no title", el.name()));
            }
            let title = title.unwrap_or_else(|| capitalized(el.name()));
            node = Some(Node { title, to: NodeTo::Page(page, anchor), children: vec![] });
        }
        let children = self.loader.children(el);
        let entries = node.as_mut().map_or(&mut *out, |n| &mut n.children);
        for child in &children {
            self.place(child, Some(page), entries);
        }
        out.extend(node);
    }

    fn add_page(&mut self, el: &El) -> usize {
        let number = self.pages.len();
        let named = id_of(el).filter(|id| id.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)));
        let same = self.pages.iter().filter(|p| p.name() == el.name()).count() + 1;
        let output = match named {
            _ if number == 0 => "index".to_string(),
            Some(id) => id,
            None => format!("{}-{same}", el.name()),
        };
        self.pages.push(el.clone());
        self.project.pages.push(Page {
            file: el.path().into(),
            title: vec![],
            has_heading: false,
            blocks: vec![],
            output: output + ".html",
        });
        number
    }

    fn render_pages(&mut self) {
        for (i, el) in self.pages.clone().iter().enumerate() {
            let title = self.title(el).unwrap_or_else(|| vec![Inline::Text(capitalized(el.name()))]);
            let blocks = self.section_body(el, 1);
            self.project.pages[i].title = title;
            self.project.pages[i].blocks = blocks;
        }
    }

    /// What an element's title says. It can be in the element, or in its `info`.
    fn title(&mut self, el: &El) -> Option<Inlines> {
        let title = self.title_element(el)?;
        Some(self.inlines(&title))
    }

    fn title_element(&mut self, el: &El) -> Option<El> {
        if el.name() == "refentry" {
            let meta = self.loader.child(el, &["refmeta"]);
            let named = self.loader.child(el, &["refnamediv"]);
            let title = meta.as_ref().and_then(|m| self.loader.child(m, &["refentrytitle"]));
            let title = title.or_else(|| self.loader.child(named.as_ref()?, &["refdescriptor"]));
            let title = title.or_else(|| self.loader.child(named.as_ref()?, &["refname"]));
            // some books name the thing they describe only in its synopsis
            return title.or_else(|| self.named_in(&meta?));
        }
        let children = self.loader.children(el);
        let direct = children.iter().find(|c| c.name() == "title").cloned();
        direct.or_else(|| {
            let info = children.iter().find(|c| is_info(c))?;
            self.loader.child(info, &["title"])
        })
    }

    /// The first name of a variable, function or the like.
    fn named_in(&mut self, el: &El) -> Option<El> {
        const NAMES: [&str; 5] = ["varname", "function", "methodname", "classname", "command"];
        self.loader.children(el).into_iter().find_map(|c| if NAMES.contains(&c.name()) { Some(c) } else { self.named_in(&c) })
    }

    /// Everything in a chapter or section after its title, without what has a page of its own.
    fn section_body(&mut self, el: &El, level: u8) -> Vec<Block> {
        let holder = HOLDERS.contains(&el.name());
        let mut out = vec![];
        let content = self.loader.content(el).into_iter().filter(|c| match c {
            Content::El(e) => {
                let paged = holder && PAGES.contains(&e.name()) && e.name() != "partintro";
                !paged && !matches!(e.name(), "title" | "titleabbrev" | "index" | "toc")
            }
            Content::Text(_) => true,
        });
        let content: Vec<Content> = content.collect();
        out.extend(self.flow_of(content, level));
        out
    }

    /// A subtitle, who wrote it and when, and the notices, for the page they belong to.
    fn info(&mut self, el: &El, level: u8) -> Vec<Block> {
        let mut out = vec![];
        for part in self.loader.children(el) {
            match part.name() {
                "subtitle" => {
                    let text = self.styled(&part, Style::Emphasis);
                    out.push(Block::new(BlockKind::Para(text)));
                }
                "author" | "editor" | "authorgroup" | "copyright" => {
                    let mut text = self.words(&part);
                    if part.name() == "copyright" {
                        text = format!("Copyright © {text}");
                    }
                    out.push(Block::new(BlockKind::Para(vec![Inline::Text(text)])));
                }
                "abstract" | "legalnotice" => out.extend(self.block(&part, level).unwrap_or_default()),
                _ => {}
            }
        }
        out
    }

    /// The words of elements that are only data, such as a name in its parts.
    fn words(&mut self, el: &El) -> String {
        let mut parts = vec![];
        for c in self.loader.content(el) {
            match c {
                Content::Text(t) => parts.push(t.trim().to_string()),
                Content::El(e) => parts.push(self.words(&e)),
            }
        }
        parts.retain(|p| !p.is_empty());
        parts.join(" ")
    }

    /// Where an id is. Reported when it's nowhere.
    fn target(&mut self, el: &El, id: &str) -> Target {
        match self.ids.get(id) {
            Some(to) => Target::Place { file: to.path().into(), anchor: Some(id.to_string()) },
            None => {
                self.loader.report(el, Severity::Error, format!("There's no element with the id {id}"));
                Target::Broken(id.to_string())
            }
        }
    }

    /// The text of a link that has none of its own.
    fn text_for(&mut self, el: &El, id: &str) -> Inlines {
        let id = el.filled("endterm").unwrap_or_else(|| id.to_string());
        let Some(to) = self.ids.get(&id).cloned().filter(|_| self.titles < 4) else {
            return vec![Inline::Text(id)];
        };
        if let Some(label) = to.filled("xreflabel") {
            return vec![Inline::Text(label)];
        }
        self.titles += 1;
        let text = match self.title(&to) {
            Some(title) => title,
            None => {
                let named = match to.name() {
                    "varlistentry" => self.loader.child(&to, &["term"]),
                    "glossentry" => self.loader.child(&to, &["glossterm"]),
                    "biblioentry" | "bibliomixed" => self.loader.child(&to, &["abbrev", "title", "citetitle"]),
                    _ if el.filled("endterm").is_some() => Some(to),
                    _ => None,
                };
                named.map(|n| self.inlines(&n)).unwrap_or_else(|| vec![Inline::Text(id)])
            }
        };
        self.titles -= 1;
        text
    }

    /// An inline that may be a link: DocBook 5 lets any of them be one.
    fn linked(&mut self, el: &El, body: Inlines) -> Inlines {
        let to = if let Some(id) = el.filled("linkend") {
            Some(self.target(el, &id))
        } else {
            xlink_href(el).or(el.filled("url")).map(|href| match href.strip_prefix('#') {
                Some(id) => self.target(el, id),
                None => target_of(el, &href),
            })
        };
        match to {
            Some(to) => vec![Inline::Link { to, body }],
            None => body,
        }
    }

    fn image(&mut self, el: &El) -> Inlines {
        if let Some(file) = el.filled("fileref") {
            return vec![Inline::Image { to: target_of(el, &file), alt: String::new() }];
        }
        let children = self.loader.children(el);
        let alt = children.iter().find(|c| matches!(c.name(), "alt" | "textobject")).cloned();
        let alt = alt.map(|a| self.loader.words(&a)).unwrap_or_default();
        // The objects are alternatives for the same thing. A web page is asked for before print.
        let objects: Vec<_> = children.iter().filter(|c| c.name() == "imageobject").collect();
        let web = |o: &&&El| o.attr("role").is_some_and(|r| r == "html" || r == "web");
        let object = objects.iter().find(web).or(objects.first()).map(|o| (*o).clone());
        let data = object.and_then(|o| self.loader.child(&o, &["imagedata"]));
        match data.and_then(|d| Some((d.filled("fileref")?, d))) {
            Some((file, data)) => vec![Inline::Image { to: target_of(&data, &file), alt }],
            None => {
                if !children.iter().any(|c| c.name() == "textobject") {
                    self.loader.report(el, Severity::NotYet, "Only images from a file can be shown here");
                }
                vec![Inline::Text(alt)]
            }
        }
    }

    fn items(&mut self, el: &El, names: &[&str], level: u8) -> (Option<Inlines>, Vec<Block>, Vec<Item>) {
        let (mut title, mut before, mut items) = (None, vec![], vec![]);
        for e in self.loader.children(el) {
            if names.contains(&e.name()) {
                items.push(Item { id: id_of(&e), checked: None, body: self.flow(&e, level) });
            } else if e.name() == "title" {
                title = Some(self.inlines(&e));
            } else if let Some(blocks) = self.block(&e, level) {
                before.extend(blocks);
            }
        }
        (title, before, items)
    }

    fn definitions(&mut self, el: &El, level: u8) -> Vec<Definition> {
        let entries = self.loader.children(el);
        self.definitions_of(&entries, level)
    }

    fn definitions_of(&mut self, entries: &[El], level: u8) -> Vec<Definition> {
        let mut out = vec![];
        for entry in entries {
            let mut d = Definition { id: id_of(entry), ..Default::default() };
            match entry.name() {
                "varlistentry" | "glossentry" => {
                    for part in self.loader.children(entry) {
                        match part.name() {
                            "term" | "glossterm" => d.terms.push(self.inlines(&part)),
                            "listitem" | "glossdef" => d.body.extend(self.flow(&part, level)),
                            "glosssee" => d.body.push(self.see(&part)),
                            _ => {}
                        }
                    }
                }
                "qandaentry" => {
                    for part in self.loader.children(entry) {
                        match part.name() {
                            "question" => {
                                let words = self.loader.words(&part);
                                d.terms.push(vec![Inline::Text(words)]);
                            }
                            "answer" => d.body.extend(self.flow(&part, level)),
                            _ => {}
                        }
                    }
                }
                "qandadiv" | "glossdiv" | "glosslist" => {
                    out.extend(self.definitions(entry, level));
                    continue;
                }
                _ => continue,
            }
            out.push(d);
        }
        out
    }

    /// "See" or "See also" another entry of a glossary.
    fn see(&mut self, el: &El) -> Block {
        let mut text = self.inlines(el);
        if let Some(id) = el.filled("otherterm") {
            if plain(&text).is_empty() {
                text = self.text_for(el, &id);
            }
            text = vec![Inline::Link { to: self.target(el, &id), body: text }];
        }
        text.insert(0, Inline::Text(if el.name() == "glosssee" { "See " } else { "See also " }.into()));
        Block::new(BlockKind::Para(text))
    }

    fn revisions(&mut self, el: &El, level: u8) -> Vec<Definition> {
        let mut out = vec![];
        for revision in self.loader.children(el).iter().filter(|r| r.name() == "revision") {
            let mut d = Definition { id: id_of(revision), ..Default::default() };
            let mut term = vec![];
            for part in self.loader.children(revision) {
                match part.name() {
                    "revdescription" | "revremark" => d.body.extend(self.flow(&part, level)),
                    _ => term.push(self.words(&part)),
                }
            }
            d.terms.push(vec![Inline::Text(term.join(", "))]);
            out.push(d);
        }
        out
    }

    /// A table written with HTML's elements, which DocBook also allows.
    fn html_table(&mut self, el: &El, level: u8) -> Block {
        let (mut title, mut head, mut body) = (None, vec![], vec![]);
        let mut stack: Vec<El> = self.loader.children(el);
        stack.reverse();
        while let Some(e) = stack.pop() {
            match e.name() {
                "title" | "caption" => title = Some(self.inlines(&e)),
                "thead" | "tbody" | "tfoot" => {
                    let mut rows = self.loader.children(&e);
                    rows.reverse();
                    stack.extend(rows);
                }
                "tr" => {
                    let in_head = e.parent().is_some_and(|p| p.name() == "thead");
                    let span = |c: &El, name: &str| c.attr(name).and_then(|n| n.parse().ok()).unwrap_or(1);
                    let cells = self.loader.children(&e).iter().map(|c| Cell {
                        columns: span(c, "colspan"),
                        rows: span(c, "rowspan"),
                        align: None,
                        header: c.name() == "th",
                        body: self.flow(c, level),
                    }).collect();
                    if in_head { head.push(cells) } else { body.push(cells) }
                }
                _ => {}
            }
        }
        Block::with_id(id_of(el), BlockKind::Table { title, head, body })
    }

    fn finish(&mut self) {
        for file in self.loader.all() {
            let references = references_in(&file.doc, &file.source.text, Vocabulary::DocBook);
            self.project.sources.push((file.source.clone(), references));
        }
        if let Some(root) = self.project.root.clone().and_then(|r| self.loader.root(&r)) {
            schemas::check_docbook(&mut self.loader, &root);
        }
        self.project.problems.append(&mut self.loader.problems);
        // Anything whose namespace is from another vocabulary was shown as text.
        if let Some(root) = self.pages.first() {
            let doc = &root.file.doc;
            let prefix = xml::split_name(doc.nodes[root.id].name()).0;
            if let Some(other) = doc.namespace(root.id, prefix).filter(|n| *n != DOCBOOK) {
                let message = format!("{other} isn't DocBook's namespace, {DOCBOOK}");
                let source = root.file.source.clone();
                self.project.report(&source, root.at(), Severity::Warning, message);
            }
        }
    }
}

fn is_info(el: &El) -> bool {
    el.name() == "info" || (el.name().ends_with("info") && !matches!(el.name(), "releaseinfo" | "refsynopsisdivinfo"))
}

impl<'a> Render<'a> for DocBook<'a> {
    fn loader(&mut self) -> &mut Loader<'a> {
        &mut self.loader
    }

    fn anchor(&mut self, el: &El) -> Option<String> {
        id_of(el)
    }

    fn block(&mut self, el: &El, level: u8) -> Option<Vec<Block>> {
        let id = id_of(el);
        let name = el.name();
        if is_info(el) {
            return Some(self.info(el, level));
        }
        let kind = match name {
            _ if SECTIONS.contains(&name) || matches!(name, "glossary" | "bibliography" | "partintro" | "refsect2" | "refsect3" | "refsynopsisdiv") => {
                let id = self.page_ids.get(&el.key()).cloned().or(id.clone());
                let title = self.title(el).or((name != "partintro").then(|| {
                    vec![Inline::Text(if name == "refsynopsisdiv" { "Synopsis".into() } else { capitalized(name) })]
                }));
                let mut body = self.section_body(el, level + 1);
                if let Some(title) = title {
                    body.insert(0, Block::with_id(id, BlockKind::Heading(level + 1, title)));
                    return Some(body);
                }
                BlockKind::Group(body)
            }
            "para" | "simpara" if self.only_inline(el) => BlockKind::Para(self.inlines(el)),
            "para" | "simpara" | "listitem" | "legalnotice" | "programlistingco" | "screenco" => BlockKind::Group(self.flow(el, level)),
            "bridgehead" => BlockKind::Heading(level + 1, self.inlines(el)),
            "formalpara" => {
                let (title, mut body) = self.titled(el, level);
                if let (Some(title), Some(Block { kind: BlockKind::Para(first), .. })) = (title, body.first_mut()) {
                    first.splice(0..0, [Inline::Styled(Style::Strong, title), Inline::Text(" ".into())]);
                }
                BlockKind::Group(body)
            }
            "itemizedlist" | "orderedlist" | "procedure" | "substeps" | "stepalternatives" | "calloutlist" | "simplelist"
            | "bibliolist" => {
                let ordered = matches!(name, "orderedlist" | "procedure" | "substeps" | "calloutlist");
                let start = el.attr("startingnumber").and_then(|n| n.parse().ok()).unwrap_or(1);
                let (title, before, items) = self.items(el, &["listitem", "step", "callout", "member", "bibliomixed", "biblioentry"], level);
                let list = BlockKind::List { start: ordered.then_some(start), items };
                if title.is_none() && before.is_empty() {
                    list
                } else {
                    let title = title.map(|t| Block::new(BlockKind::Para(vec![Inline::Styled(Style::Strong, t)])));
                    BlockKind::Group(title.into_iter().chain(before).chain([Block::new(list)]).collect())
                }
            }
            "variablelist" | "glosslist" | "qandaset" | "glossdiv" | "varlistentry" | "glossentry" => {
                let one = matches!(name, "varlistentry" | "glossentry");
                let definitions = if one { self.definitions_of(std::slice::from_ref(el), level) } else { self.definitions(el, level) };
                let list = Block::new(BlockKind::Definitions(definitions));
                match self.title(el).filter(|_| !one) {
                    Some(title) => BlockKind::Group(vec![Block::new(BlockKind::Para(vec![Inline::Styled(Style::Strong, title)])), list]),
                    None => return Some(vec![list]),
                }
            }
            "glosssee" | "glossseealso" => return Some(vec![self.see(el)]),
            "revhistory" => BlockKind::Definitions(self.revisions(el, level)),
            "programlisting" | "screen" | "synopsis" | "literallayout" | "address" | "funcsynopsisinfo" | "classsynopsisinfo" => {
                BlockKind::Code { language: el.filled("language"), text: self.inlines(el) }
            }
            "cmdsynopsis" | "funcsynopsis" | "classsynopsis" | "methodsynopsis" | "fieldsynopsis"
            | "productionset" => {
                self.loader.report(el, Severity::NotYet, format!("<{name}> is shown as its words, without its layout"));
                BlockKind::Code { language: None, text: vec![Inline::Text(self.loader.words(el))] }
            }
            "blockquote" | "epigraph" => BlockKind::Quote(self.flow(el, level)),
            "attribution" => {
                let mut text = self.inlines(el);
                text.insert(0, Inline::Text("— ".into()));
                BlockKind::Para(text)
            }
            "note" | "tip" | "important" | "warning" | "caution" | "danger" | "sidebar" | "abstract" => {
                let (title, body) = self.titled(el, level);
                let title = title.or((name != "sidebar").then(|| vec![Inline::Text(capitalized(name))]));
                BlockKind::Admonition { kind: name.into(), title, body }
            }
            "figure" | "informalfigure" | "example" | "informalexample" | "equation" | "informalequation" | "screenshot" => {
                let (title, body) = self.titled(el, level);
                BlockKind::Figure { title, body }
            }
            "mediaobject" | "imageobject" | "graphic" => {
                let caption = self.loader.child(el, &["caption"]);
                let mut body = vec![Block::new(BlockKind::Para(self.image(el)))];
                body.extend(caption.map(|c| self.flow(&c, level)).unwrap_or_default());
                BlockKind::Group(body)
            }
            "table" | "informaltable" => {
                let cals = self.loader.child(el, &["tgroup"]).is_some();
                return Some(vec![if cals { self.cals_table(el, level) } else { self.html_table(el, level) }]);
            }
            "refnamediv" => {
                let purpose = self.loader.child(el, &["refpurpose"]);
                BlockKind::Para(purpose.map(|p| self.inlines(&p)).unwrap_or_default())
            }
            "biblioentry" | "bibliomixed" => BlockKind::Para(vec![Inline::Text(self.words(el))]),
            "areaspec" => return Some(vec![]),
            // what only the people writing or a program reads
            "remark" | "indexterm" | "titleabbrev" | "refmeta" | "index" | "toc" | "annotation" | "refclass" => return Some(vec![]),
            _ => return None,
        };
        Some(vec![Block::with_id(id, kind)])
    }

    fn inline(&mut self, el: &El) -> Inlines {
        let mut out: Inlines = id_of(el).map(Inline::Anchor).into_iter().collect();
        let name = el.name();
        match name {
            "anchor" => return out,
            "remark" | "indexterm" | "alt" | "co" | "area" | "areaspec" | "annotation" | "textobject" => return vec![],
            "xref" => {
                let body = match el.filled("linkend") {
                    Some(id) => self.text_for(el, &id),
                    None => xlink_href(el).map(|h| match h.strip_prefix('#') {
                        Some(id) => self.text_for(el, id),
                        None => vec![Inline::Text(h)],
                    }).unwrap_or_default(),
                };
                out.extend(self.linked(el, body));
                return out;
            }
            "footnote" => {
                out.push(Inline::Footnote(self.flow(el, 1)));
                return out;
            }
            "inlinemediaobject" | "inlinegraphic" | "imagedata" => {
                out.extend(self.image(el));
                return out;
            }
            "olink" => self.loader.report(el, Severity::NotYet, "Links to other documents with olink aren't supported"),
            "menuchoice" | "keycombo" => {
                let between = if name == "menuchoice" { " > " } else { "+" };
                for (i, e) in self.loader.children(el).iter().filter(|e| e.name() != "shortcut").enumerate() {
                    if i > 0 {
                        out.push(Inline::Text(between.into()));
                    }
                    out.extend(self.inline(e));
                }
                return out;
            }
            _ => {}
        }
        let mut body = self.inlines(el);
        if plain(&body).is_empty() && matches!(name, "link" | "ulink") {
            let address = xlink_href(el).or(el.filled("url"));
            body = match (el.filled("linkend"), address) {
                (Some(id), _) => self.text_for(el, &id),
                (None, Some(a)) => vec![Inline::Text(a)],
                _ => vec![],
            };
        }
        let style = match name {
            "emphasis" => match el.attr("role").as_deref() {
                Some("bold" | "strong") => Some(Style::Strong),
                Some("underline") => Some(Style::Underline),
                Some("strikethrough") => Some(Style::Strike),
                _ => Some(Style::Emphasis),
            },
            "firstterm" | "foreignphrase" => Some(Style::Emphasis),
            "citetitle" => Some(Style::Cite),
            "quote" => Some(Style::Quote),
            "subscript" => Some(Style::Subscript),
            "superscript" => Some(Style::Superscript),
            "replaceable" => Some(Style::Placeholder),
            "guimenu" | "guimenuitem" | "guisubmenu" | "guibutton" | "guilabel" | "guiicon" => Some(Style::Interface),
            "keycap" | "keysym" | "keycode" => Some(Style::Key),
            "literal" | "code" | "command" | "filename" | "option" | "userinput" | "systemitem" | "constant" | "varname"
            | "parameter" | "function" | "classname" | "methodname" | "interfacename" | "exceptionname" | "type" | "envar"
            | "prompt" | "computeroutput" | "returnvalue" | "property" | "symbol" | "token" | "markup" | "uri" | "errorcode"
            | "structname" | "structfield" | "enumvalue" | "initializer" | "optional" | "package" | "email" => Some(Style::Code),
            "tag" | "sgmltag" => {
                let (open, close) = match el.attr("class").as_deref() {
                    Some("attribute") => ("@", ""),
                    Some("attvalue" | "attributevalue" | "localname" | "prefix" | "namespace") => ("", ""),
                    Some("starttag") => ("<", ">"),
                    Some("endtag") => ("</", ">"),
                    Some("emptytag") => ("<", "/>"),
                    Some("genentity" | "numcharref") => ("&", ";"),
                    Some("paramentity") => ("%", ";"),
                    Some("pi" | "xmlpi") => ("<?", "?>"),
                    Some("comment" | "sgmlcomment") => ("<!--", "-->"),
                    _ => ("", ""),
                };
                body.insert(0, Inline::Text(open.into()));
                body.push(Inline::Text(close.into()));
                Some(Style::Code)
            }
            _ => None,
        };
        match name {
            "trademark" => body.push(Inline::Text(match el.attr("class").as_deref() {
                Some("registered") => "®",
                Some("copyright") => "©",
                Some("service") => "℠",
                _ => "™",
            }.into())),
            _ if style.is_none() => {
                const QUIET: [&str; 38] = [
                    "inlineequation", "mathphrase",
                    "link", "ulink", "olink", "phrase", "application", "productname", "productnumber", "acronym", "abbrev",
                    "glossterm", "personname", "firstname", "surname", "givenname", "orgname", "author", "editor", "date",
                    "wordasword", "citation", "citerefentry", "refentrytitle", "manvolnum", "database", "hardware",
                    "interface", "medialabel", "mousebutton", "accel", "person", "honorific", "othername", "org",
                    "subtitle", "lineannotation", "footnoteref",
                ];
                if !QUIET.contains(&name) && self.unknown.insert(name.to_string()) {
                    self.loader.report(el, Severity::NotYet, schemas::unknown_element(name));
                }
            }
            _ => {}
        }
        if let Some(style) = style {
            body = vec![Inline::Styled(style, body)];
        }
        out.extend(self.linked(el, body));
        out
    }
}

impl DocBook<'_> {
    /// Has a paragraph nothing in it that needs a block of its own? A DocBook paragraph can hold lists and more.
    fn only_inline(&mut self, el: &El) -> bool {
        const BLOCKS: [&str; 38] = [
            "productionset",
            "programlistingco", "screenco", "revhistory",
            "itemizedlist", "orderedlist", "variablelist", "simplelist", "procedure", "calloutlist", "glosslist", "qandaset",
            "programlisting", "screen", "synopsis", "literallayout", "address", "cmdsynopsis", "funcsynopsis",
            "classsynopsis", "blockquote", "note", "tip", "important", "warning", "caution", "danger", "figure",
            "informalfigure", "example", "informalexample", "equation", "informalequation", "mediaobject", "table",
            "informaltable", "graphic", "bibliolist",
        ];
        !self.loader.children(el).iter().any(|c| BLOCKS.contains(&c.name()))
    }
}

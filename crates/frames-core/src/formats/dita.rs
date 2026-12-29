//! DITA: a map (`.ditamap`) holds the tree, and each topic is an XML file.
//!
//! Written from the OASIS DITA 1.3 specification. What it says about maps is followed here: which maps come in through
//! others, how attributes pass from a topicref to those inside it, which definition of a key counts, and which title a
//! topic gets. What isn't done yet (filtering, key scopes, relationship tables, chunking) is reported where it's used.

use crate::doc::*;
use crate::files::Files;
use crate::formats::is_markdown;
use crate::formats::markdown::{self, capitalized};
use crate::formats::xmlfile::{El, Key, Loader, Render, Vocabulary, references_in, target_of};
use crate::paths::{self, extension, folder};
use crate::project::{Format, Node, NodeTo, Page, Project, Result, Severity, Spot, error};
use crate::reference::Target;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

pub fn open(root: &Path, files: &Files) -> Result<Project> {
    let mut loader = Loader::new(files);
    let Some(map) = loader.root(root) else {
        return error(format!("{} can't be read as XML", root.display()));
    };
    let project = Project::new(Format::Dita, Some(root.into()), folder(root).into());
    let mut d = Dita {
        loader,
        project,
        keys: HashMap::new(),
        topics: HashSet::new(),
        unknown: HashSet::new(),
        conrefs: vec![],
        as_written: HashSet::new(),
        titles: 0,
    };
    d.find_keys(&map);
    d.project.title = d.map_title(&map);
    d.project.language = map.filled("xml:lang");
    let mut tree = vec![];
    d.walk(&map, &Context::default(), &mut vec![root.into()], &mut tree);
    d.project.tree = tree;
    d.render_pages();
    d.project.settle_anchors();
    d.finish();
    Ok(d.project)
}

enum Conref {
    /// There's none, or not one that Frames follows.
    AsWritten,
    Found(El),
    Nothing,
}

struct Dita<'a> {
    loader: Loader<'a>,
    project: Project,
    keys: HashMap<String, El>,
    /// The topics whose ids have been noted.
    topics: HashSet<PathBuf>,
    unknown: HashSet<String>,
    /// The elements being put in through conref, to notice one that contains itself.
    conrefs: Vec<Key>,
    /// The elements to show as they are.
    as_written: HashSet<Key>,
    /// How many titles deep a link's text is being looked up.
    titles: usize,
}

/// What a topicref passes on to those inside it.
#[derive(Clone, Default)]
struct Context {
    resource_only: bool,
    hidden: bool,
    scope: Option<String>,
    format: Option<String>,
}

/// Elements of a map that aren't entries of the tree.
const NOT_ENTRIES: [&str; 12] = [
    "title", "topicmeta", "bookmeta", "booktitle", "reltable", "anchor", "navref", "data", "data-about", "ditavalref",
    "ux-window", "topicsetref",
];

impl<'a> Dita<'a> {
    // --- The map --------------------------------------------------------------------------------------------------

    fn is_map(target: &str, format: Option<&str>) -> bool {
        format == Some("ditamap") || (format.is_none() && extension(Path::new(paths::split_address(target).0)) == "ditamap")
    }

    /// Every key, level by level: a map's own definitions count before those of the maps it brings in.
    fn find_keys(&mut self, map: &El) {
        let mut queue = VecDeque::from([map.clone()]);
        let mut seen = HashSet::from([map.path().to_path_buf()]);
        while let Some(map) = queue.pop_front() {
            let mut stack = vec![map];
            while let Some(el) = stack.pop() {
                for key in el.attr("keys").unwrap_or_default().split_whitespace() {
                    self.keys.entry(key.to_string()).or_insert_with(|| el.clone());
                }
                if el.filled("keyscope").is_some() {
                    self.loader.report(&el, Severity::NotYet, "Key scopes aren't supported: every key is in one scope");
                }
                if let Some(href) = el.filled("href").filter(|h| Self::is_map(h, el.attr("format").as_deref()))
                    && let Target::Place { file, .. } = target_of(&el, &href)
                    && seen.insert(file.clone())
                    && let Some(submap) = self.loader.root(&file)
                {
                    queue.push_back(submap);
                }
                let mut children = self.loader.children(&el);
                children.reverse();
                stack.extend(children);
            }
        }
    }

    fn map_title(&mut self, map: &El) -> String {
        let title = self.loader.child(map, &["title", "booktitle"]);
        let title = title.map(|t| {
            let main = self.loader.child(&t, &["mainbooktitle"]);
            plain(&self.inlines(&main.unwrap_or(t)))
        });
        title.or(map.filled("title")).filter(|t| !t.is_empty()).unwrap_or_else(|| {
            map.path().file_stem().unwrap_or_default().to_string_lossy().into_owned()
        })
    }

    fn walk(&mut self, parent: &El, context: &Context, maps: &mut Vec<PathBuf>, out: &mut Vec<Node>) {
        for el in self.loader.children(parent) {
            if NOT_ENTRIES.contains(&el.name()) {
                if matches!(el.name(), "reltable" | "ditavalref" | "navref" | "topicsetref") {
                    let what = match el.name() {
                        "reltable" => "Relationship tables aren't supported: the links they make are missing",
                        "ditavalref" => "Filtering with DITAVAL isn't supported: everything is shown",
                        _ => "This way of bringing in another map isn't supported",
                    };
                    self.loader.report(&el, Severity::NotYet, what);
                }
                continue;
            }
            self.topicref(&el, context, maps, out);
        }
    }

    fn topicref(&mut self, el: &El, context: &Context, maps: &mut Vec<PathBuf>, out: &mut Vec<Node>) {
        for (attribute, what) in [("copy-to", "copy-to"), ("chunk", "chunk")] {
            if el.filled(attribute).is_some() {
                self.loader.report(el, Severity::NotYet, format!("{what} isn't supported: each topic gets a page of its own"));
            }
        }
        let key = el.filled("keyref").and_then(|k| self.key(el, &k));
        let source = key.as_ref().filter(|k| k.filled("href").is_some()).unwrap_or(el);
        let mut inner = context.clone();
        inner.scope = el.filled("scope").or(source.filled("scope")).or(inner.scope);
        inner.format = el.filled("format").or(source.filled("format")).or(inner.format);
        inner.resource_only = match el.attr("processing-role").as_deref() {
            Some("resource-only") => true,
            Some("normal") => false,
            // the DTD gives a keydef this value when it doesn't say
            _ => el.name() == "keydef" || context.resource_only,
        };
        inner.hidden = match el.attr("toc").as_deref() {
            Some("no") => true,
            Some("yes") => false,
            _ => el.name() == "glossref" || context.hidden,
        };
        let shown = !inner.resource_only && !inner.hidden;
        let href = source.filled("href");
        let place = href.as_ref().map(|h| target_of(source, h));
        let (scope, format) = (inner.scope.as_deref().unwrap_or("local"), inner.format.as_deref());

        let to = match (&href, place) {
            (Some(h), Some(Target::Place { file, .. })) if scope == "local" && Self::is_map(h, format) => {
                // The map's entries go here. What it was told passes on, except that it is a map.
                let context = Context { format: None, ..inner.clone() };
                if maps.contains(&file) {
                    self.loader.report(el, Severity::Error, format!("{} includes itself", file.display()));
                } else if let Some(map) = self.loader.root(&file) {
                    maps.push(file);
                    self.walk(&map, &context, maps, out);
                    maps.pop();
                }
                inner.format = None;
                None
            }
            (Some(_), Some(Target::Place { file, anchor })) if scope == "local" && is_topic(&file, format) => {
                Some(self.topic_entry(file, anchor, !inner.resource_only))
            }
            (Some(_), Some(Target::Place { file, .. })) if scope == "local" => Some(if !self.loader.files.is_file(&file) {
                NodeTo::Missing(file)
            } else if !is_markdown(&file) {
                NodeTo::File(file)
            } else if inner.resource_only {
                NodeTo::Heading
            } else {
                // its format can be markdown, mdita, or a name that a plugin of the toolkit gave it
                NodeTo::Page(self.page_for(&file), None)
            }),
            (Some(h), Some(_)) => Some(NodeTo::External(h.clone())),
            _ => None,
        };
        let mut children = vec![];
        // An attribute of a map or a web address isn't meant for the topics inside.
        if to.as_ref().is_some_and(|t| matches!(t, NodeTo::External(_) | NodeTo::File(_))) {
            (inner.scope, inner.format) = (context.scope.clone(), context.format.clone());
        }
        self.walk(el, &inner, maps, &mut children);
        let title = self.entry_title(el, key.as_ref(), to.as_ref());
        match (to, title) {
            (Some(to), title) if shown => {
                let title = title.unwrap_or_else(|| href.unwrap_or_default());
                out.push(Node { title, to, children });
            }
            // a heading: a topichead, or a part with only a title
            (None, Some(title)) if shown && href.is_none() => out.push(Node { title, to: NodeTo::Heading, children }),
            _ => out.extend(children),
        }
    }

    fn topic_entry(&mut self, file: PathBuf, anchor: Option<String>, publish: bool) -> NodeTo {
        if self.loader.root(&file).is_none() {
            return NodeTo::Missing(file);
        }
        if publish {
            self.page_for(&file);
        }
        self.note_ids(&file);
        let id = anchor.and_then(|a| self.project.anchors[&file].get(&a).map(|s| s.id.clone())).filter(|i| !i.is_empty());
        self.project.page_of.get(&file).map_or(NodeTo::Heading, |&p| NodeTo::Page(p, id))
    }

    /// The page for a file. What's on it follows once every key and page is known.
    fn page_for(&mut self, file: &Path) -> usize {
        if let Some(&page) = self.project.page_of.get(file) {
            return page;
        }
        let page = self.project.pages.len();
        self.project.page_of.insert(file.into(), page);
        let (title, blocks, output) = Default::default();
        self.project.pages.push(Page { file: file.into(), title, has_heading: false, blocks, output });
        page
    }

    /// A Markdown file as a topic. It isn't in DITA itself, but the DITA Open Toolkit and Lightweight DITA allow it.
    fn markdown(&mut self, file: &Path) -> Option<markdown::Topic> {
        let source = self.loader.files.read(file).ok()?;
        let options = markdown::Options { attributes: true, ..markdown::Options::github() };
        Some(markdown::read(&source.text, file, &options))
    }

    /// The title an entry shows: the topic's own, unless the map says to use its navigation title.
    fn entry_title(&mut self, el: &El, key: Option<&El>, to: Option<&NodeTo>) -> Option<String> {
        let mut own = None;
        for e in [Some(el), key].into_iter().flatten() {
            if own.is_none() {
                own = self.navigation_title(e);
            }
        }
        let locked = el.attr("locktitle").as_deref() == Some("yes");
        if let (Some(NodeTo::Page(page, _)), false) = (to, locked && own.is_some()) {
            let file = self.project.pages[*page].file.clone();
            let anchor = el.filled("href").and_then(|h| h.split_once('#').map(|(_, a)| a.to_string()));
            if let Some(title) = self.title_at(&file, anchor.as_deref()) {
                return Some(plain(&title));
            }
        }
        own
    }

    fn navigation_title(&mut self, el: &El) -> Option<String> {
        let meta = self.loader.child(el, &["topicmeta"]);
        let title = meta.and_then(|m| self.loader.child(&m, &["navtitle", "linktext"]));
        let title = title.map(|t| plain(&self.inlines(&t))).filter(|t| !t.is_empty());
        title.or(el.filled("navtitle"))
    }

    // --- Keys and links ---------------------------------------------------------------------------------------------

    /// The element that defines a key. One key can point to another.
    fn key(&mut self, used: &El, name: &str) -> Option<El> {
        let name = name.split('/').next().unwrap_or("");
        let Some(mut el) = self.keys.get(name).cloned() else {
            self.loader.report(used, Severity::Error, format!("No map defines the key {name}"));
            return None;
        };
        for _ in 0..16 {
            let next = el.filled("keyref").filter(|_| el.filled("href").is_none());
            match next.and_then(|k| self.keys.get(k.split('/').next().unwrap_or("")).cloned()) {
                Some(next) => el = next,
                None => break,
            }
        }
        Some(el)
    }

    /// Where an element's `keyref` or `href` leads.
    fn link(&mut self, el: &El) -> Option<Target> {
        if let Some(keyref) = el.filled("keyref") {
            let key = self.key(el, &keyref);
            if let Some((key, href)) = key.as_ref().and_then(|k| Some((k, k.filled("href")?))) {
                if matches!(key.attr("scope").as_deref(), Some("external" | "peer")) {
                    return Some(Target::External(href));
                }
                let mut target = target_of(key, &href);
                if let (Target::Place { anchor, file }, Some((_, element))) = (&mut target, keyref.split_once('/')) {
                    // key/element: an element of the topic the key stands for
                    self.note_ids(file);
                    let topic = anchor.clone().or_else(|| self.first_topic(file));
                    *anchor = topic.map(|t| format!("{t}/{element}"));
                }
                return Some(target);
            }
        }
        let href = el.filled("href")?;
        if matches!(el.attr("scope").as_deref(), Some("external" | "peer")) {
            return Some(Target::External(href));
        }
        Some(target_of(el, &href))
    }

    fn first_topic(&mut self, file: &Path) -> Option<String> {
        let root = self.loader.root(file)?;
        let topic = if root.name() == "dita" { self.loader.children(&root).into_iter().next()? } else { root };
        topic.filled("id")
    }

    /// The text a key gives to an empty element that refers to it.
    fn key_text(&mut self, key: &El) -> Option<Inlines> {
        let meta = self.loader.child(key, &["topicmeta"])?;
        let mut found = self.loader.child(&meta, &["linktext"]);
        for (outer, inner) in [("keywords", "keyword"), ("metadata", "keywords")] {
            if found.is_some() {
                break;
            }
            let Some(e) = self.loader.child(&meta, &[outer]) else { continue };
            found = self.loader.child(&e, &[inner]);
            if inner == "keywords" {
                found = found.and_then(|k| self.loader.child(&k, &["keyword"]));
            }
        }
        let found = found.or_else(|| self.loader.child(&meta, &["navtitle"]))?;
        let text = self.inlines(&found);
        (!plain(&text).is_empty()).then_some(text)
    }

    /// The title of a topic, or of an element in it that has one.
    fn title_at(&mut self, file: &Path, anchor: Option<&str>) -> Option<Inlines> {
        if self.titles > 4 {
            return None;
        }
        if is_markdown(file) {
            return self.markdown(file)?.title;
        }
        let el = self.element(file, anchor)?;
        let title = self.loader.child(&el, &["title", "glossterm"])?;
        self.titles += 1;
        let text = self.inlines(&title);
        self.titles -= 1;
        Some(text)
    }

    /// The element `topic/element`, `topic`, or without either the first topic.
    fn element(&mut self, file: &Path, anchor: Option<&str>) -> Option<El> {
        let root = self.loader.root(file)?;
        let (topic, element) = match anchor.map(|a| a.split_once('/').unwrap_or((a, ""))) {
            None => return if root.name() == "dita" { self.loader.children(&root).into_iter().next() } else { Some(root) },
            Some(t) => t,
        };
        let topic = self.find(&root, topic, true)?;
        if element.is_empty() { Some(topic) } else { self.find(&topic, element, false) }
    }

    /// An element by its id. An element's id only counts within its own topic, not in the topics inside that.
    fn find(&mut self, el: &El, id: &str, topic: bool) -> Option<El> {
        if is_topic_element(el) == topic && el.attr("id").as_deref() == Some(id) {
            return Some(el.clone());
        }
        let children = self.loader.children(el);
        children.iter().filter(|c| topic || !is_topic_element(c)).find_map(|c| self.find(c, id, topic))
    }

    // --- Pages ------------------------------------------------------------------------------------------------------

    /// Notes every id in a topic file, for links to be checked against.
    fn note_ids(&mut self, file: &Path) {
        if !self.topics.insert(file.into()) {
            return;
        }
        let Some(root) = self.loader.root(file) else { return };
        let page = self.project.page_of.get(file).copied();
        let mut anchors = HashMap::new();
        let mut stack = vec![(root, String::new())];
        while let Some((el, mut topic)) = stack.pop() {
            if is_topic_element(&el) {
                topic = el.attr("id").unwrap_or_default();
                if topic.is_empty() {
                    self.loader.report(&el, Severity::Error, format!("A {} has to have an id", el.name()));
                } else {
                    let first = anchors.is_empty();
                    let id = if first { String::new() } else { topic.clone() };
                    if anchors.insert(topic.clone(), Spot { page, id }).is_some() {
                        self.loader.report(&el, Severity::Error, format!("Two topics in this file have the id {topic}"));
                    }
                }
            } else if let Some(id) = el.filled("id") {
                let spot = Spot { page, id: format!("{topic}__{id}") };
                if anchors.insert(format!("{topic}/{id}"), spot.clone()).is_some() {
                    self.loader.report(&el, Severity::Error, format!("Two elements in this topic have the id {id}"));
                }
                anchors.entry(format!("./{id}")).or_insert(spot);
            }
            let mut children = self.loader.children(&el);
            children.reverse();
            stack.extend(children.into_iter().map(|c| (c, topic.clone())));
        }
        self.project.anchors.insert(file.into(), anchors);
    }

    fn render_pages(&mut self) {
        let files: Vec<PathBuf> = self.project.pages.iter().map(|p| p.file.clone()).collect();
        let base = common_folder(&files).unwrap_or_else(|| self.project.folder.clone());
        self.project.base = base.clone();
        for (i, file) in files.iter().enumerate() {
            let path = paths::relative(&base, &file.with_extension("html")).unwrap_or_default();
            if is_markdown(file) {
                let Some(topic) = self.markdown(file) else { continue };
                let spots = topic.anchors.into_iter().map(|a| (a.clone(), Spot { page: Some(i), id: a })).collect();
                self.project.anchors.insert(file.clone(), spots);
                if let Ok(source) = self.loader.files.read(file) {
                    self.project.sources.push((source, topic.references));
                }
                let title = topic.title.unwrap_or_else(|| {
                    vec![Inline::Text(file.file_stem().unwrap_or_default().to_string_lossy().into_owned())]
                });
                let has_heading = topic.has_heading;
                self.project.pages[i] = Page { file: file.clone(), title, has_heading, blocks: topic.blocks, output: path };
                continue;
            }
            let Some(root) = self.loader.root(file) else { continue };
            let topics = if root.name() == "dita" { self.loader.children(&root) } else { vec![root] };
            let title = topics.first().and_then(|t| self.loader.child(t, &["title", "glossterm"]));
            let title = title.map(|t| self.inlines(&t)).unwrap_or_default();
            let mut blocks = vec![];
            for (n, topic) in topics.iter().enumerate() {
                blocks.extend(self.topic(topic, if n == 0 { 1 } else { 2 }, n == 0));
            }
            let page = &mut self.project.pages[i];
            (page.title, page.blocks, page.output) = (title, blocks, path);
        }
    }

    /// One topic. The first one's title is the page's, so it isn't repeated here.
    fn topic(&mut self, el: &El, level: u8, first: bool) -> Vec<Block> {
        let mut out = vec![];
        for child in self.loader.children(el) {
            match child.name() {
                "title" if first => {}
                "title" | "glossterm" => {
                    let title = self.inlines(&child);
                    if !first {
                        out.push(Block::with_id(el.filled("id"), BlockKind::Heading(level, title)));
                    }
                }
                "titlealts" | "prolog" => {}
                "related-links" => out.extend(self.related_links(&child, level)),
                _ if is_topic_element(&child) => out.extend(self.topic(&child, level + 1, false)),
                _ => match self.block(&child, level) {
                    Some(blocks) => out.extend(blocks),
                    None => out.extend(self.flow(&child, level)),
                },
            }
        }
        out
    }

    fn related_links(&mut self, el: &El, level: u8) -> Vec<Block> {
        let mut items = vec![];
        let mut stack = vec![el.clone()];
        while let Some(e) = stack.pop() {
            if e.name() == "link" {
                let body = self.xref(&e);
                items.push(Item { body: vec![Block::new(BlockKind::Para(body))], ..Default::default() });
            } else {
                let mut children = self.loader.children(&e);
                children.reverse();
                stack.extend(children);
            }
        }
        if items.is_empty() {
            return vec![];
        }
        let title = vec![Inline::Text("Related information".into())];
        vec![Block::new(BlockKind::Heading(level + 1, title)), Block::new(BlockKind::List { start: None, items })]
    }

    fn xref(&mut self, el: &El) -> Inlines {
        let target = self.link(el);
        let written = self.loader.content(el);
        let mut body = vec![];
        for c in written {
            match c {
                super::xmlfile::Content::El(e) if e.name() == "desc" => {}
                super::xmlfile::Content::El(e) if e.name() == "linktext" => body.extend(self.inlines(&e)),
                other => body.extend(self.inlines_of(vec![other])),
            }
        }
        if plain(&body).is_empty() {
            let key = el.filled("keyref").and_then(|k| self.keys.get(k.split('/').next().unwrap_or("")).cloned());
            // A key's text is the topic's. A link to something in the topic should say what that is.
            let whole = !el.filled("keyref").is_some_and(|k| k.contains('/'));
            let text = key.filter(|_| whole).and_then(|k| self.key_text(&k));
            body = text.or_else(|| match &target {
                Some(Target::Place { file, anchor }) if is_topic(file, el.attr("format").as_deref()) => {
                    let file = file.clone();
                    self.title_at(&file, anchor.as_deref()).or_else(|| self.title_at(&file, None))
                }
                _ => None,
            }).unwrap_or_else(|| {
                let text = match &target {
                    Some(Target::External(a) | Target::Broken(a)) => a.clone(),
                    _ => el.filled("href").or(el.filled("keyref")).unwrap_or_default(),
                };
                vec![Inline::Text(text)]
            });
        }
        match target {
            Some(to) => vec![Inline::Link { to, body }],
            None => body,
        }
    }

    /// Does a conref say to put another element here, and is it one to follow?
    fn has_conref(&self, el: &El) -> bool {
        (el.filled("conref").is_some() || el.filled("conkeyref").is_some()) && !self.as_written.contains(&el.key())
    }

    /// What an element's `conref` or `conkeyref` says to put in its place.
    fn resolved(&mut self, el: &El) -> Conref {
        if !self.has_conref(el) {
            return Conref::AsWritten;
        }
        if el.filled("conrefend").is_some() {
            self.loader.report(el, Severity::NotYet, "Only the first element of a conref range is shown");
        }
        if el.filled("conaction").is_some() {
            self.loader.report(el, Severity::NotYet, "Pushing content with conaction isn't supported");
            return Conref::AsWritten;
        }
        let target = if let Some(conkeyref) = el.filled("conkeyref") {
            let (name, element) = conkeyref.split_once('/').unwrap_or((&conkeyref, ""));
            let Some(key) = self.key(el, name) else { return Conref::Nothing };
            match key.filled("href").map(|h| target_of(&key, &h)) {
                Some(Target::Place { file, anchor }) => {
                    let topic = anchor.or_else(|| self.first_topic(&file)).unwrap_or_default();
                    let anchor = if element.is_empty() { topic } else { format!("{topic}/{element}") };
                    Target::Place { file, anchor: Some(anchor) }
                }
                _ => return Conref::AsWritten,
            }
        } else {
            target_of(el, &el.filled("conref").unwrap_or_default())
        };
        let Target::Place { file, anchor } = target else { return Conref::AsWritten };
        let anchor = match anchor.as_deref().and_then(|a| a.strip_prefix("./")) {
            Some(element) => {
                let topic = self.first_topic(&file).unwrap_or_default();
                Some(format!("{topic}/{element}"))
            }
            None => anchor,
        };
        self.note_ids(&file);
        match self.element(&file, anchor.as_deref()) {
            Some(found) => Conref::Found(found),
            None => {
                // A conref with a # is checked with the other links; a key's isn't.
                if let Some(what) = el.filled("conkeyref") {
                    self.loader.report(el, Severity::Error, format!("There's nothing at {what} to put here"));
                }
                Conref::Nothing
            }
        }
    }

    /// Runs something on the element a conref leads to, unless that would never end.
    fn through_conref<T>(&mut self, el: &El, run: impl FnOnce(&mut Self, &El) -> T) -> Option<T> {
        let found = match self.resolved(el) {
            Conref::Found(found) => found,
            Conref::Nothing => return None,
            Conref::AsWritten => {
                self.as_written.insert(el.key());
                return Some(run(self, el));
            }
        };
        if found.key() == el.key() || self.conrefs.contains(&found.key()) {
            self.loader.report(el, Severity::Error, "This conref puts an element inside itself");
            return None;
        }
        self.conrefs.push(found.key());
        let done = self.through_conref(&found, run);
        self.conrefs.pop();
        done
    }

    fn list(&mut self, el: &El, start: Option<u64>, level: u8) -> BlockKind {
        let mut items = vec![];
        for e in self.loader.children(el) {
            // stepsection and lihead stand between items; they're shown as items of their own
            let id = self.anchor(&e);
            if let Some(body) = self.through_conref(&e, |d, e| d.flow(e, level)) {
                items.push(Item { id, checked: None, body });
            }
        }
        BlockKind::List { start, items }
    }

    fn definitions(&mut self, el: &El, level: u8) -> BlockKind {
        let mut out = vec![];
        for entry in self.loader.children(el) {
            let id = self.anchor(&entry);
            let mut d = Definition { id, ..Default::default() };
            let parts = self.through_conref(&entry, |d, e| d.loader.children(e)).unwrap_or_default();
            for part in parts {
                let id = self.anchor(&part);
                match part.name() {
                    "dt" | "pt" | "dthd" => {
                        let mut term = self.through_conref(&part, |d, e| d.inlines(e)).unwrap_or_default();
                        term.splice(0..0, id.map(Inline::Anchor));
                        d.terms.push(term);
                    }
                    _ => d.body.extend(self.through_conref(&part, |d, e| d.flow(e, level)).unwrap_or_default()),
                }
            }
            out.push(d);
        }
        BlockKind::Definitions(out)
    }

    fn simple_table(&mut self, el: &El, level: u8) -> BlockKind {
        let (mut title, mut head, mut body) = (None, vec![], vec![]);
        for row in self.loader.children(el) {
            if row.name() == "title" {
                title = Some(self.inlines(&row));
                continue;
            }
            let header = matches!(row.name(), "sthead" | "chhead" | "prophead");
            let cells = self.through_conref(&row, |d, e| d.loader.children(e)).unwrap_or_default();
            let cells = cells.iter().map(|c| {
                let body = self.through_conref(c, |d, e| d.flow(e, level)).unwrap_or_default();
                Cell { header, body, ..Default::default() }
            }).collect();
            if header { head.push(cells) } else { body.push(cells) }
        }
        BlockKind::Table { title, head, body }
    }

    /// The other forms of a glossary term: its part of speech, acronym and so on.
    fn gloss_details(&mut self, el: &El) -> Vec<Definition> {
        let mut out = vec![];
        for part in self.loader.children(el) {
            if part.name() == "glossAlt" {
                out.extend(self.gloss_details(&part));
                continue;
            }
            // these two say what they mean in their value
            let text = match part.name() {
                "glossPartOfSpeech" | "glossStatus" => part.filled("value").map(|v| vec![Inline::Text(v)]),
                _ => Some(self.inlines(&part)),
            };
            let Some(text) = text else { continue };
            // glossShortForm -> Short form
            let name = part.name().trim_start_matches("gloss");
            let split: String = name.chars().flat_map(|c| [c.is_uppercase().then_some(' '), Some(c.to_ascii_lowercase())]).flatten().collect();
            let term = vec![Inline::Text(capitalized(split.trim()))];
            out.push(Definition { id: self.anchor(&part), terms: vec![term], body: vec![Block::new(BlockKind::Para(text))] });
        }
        out
    }

    fn code(&mut self, el: &El) -> BlockKind {
        let language = el.filled("outputclass").map(|c| {
            let word = c.split_whitespace().next().unwrap_or("").to_string();
            word.trim_start_matches("language-").to_string()
        });
        BlockKind::Code { language, text: self.inlines(el) }
    }

    /// Puts it all in the project: the files read and what they refer to, and the problems found on the way.
    fn finish(&mut self) {
        for file in self.loader.all() {
            let path = &file.source.path;
            let map = file.doc.root().is_some_and(|r| {
                let name = file.doc.nodes[r].name();
                name.ends_with("map") || extension(path) == "ditamap"
            });
            let vocabulary = if map { Vocabulary::DitaMap } else { Vocabulary::DitaTopic };
            let references = references_in(&file.doc, &file.source.text, vocabulary);
            for r in &references {
                // A link to a topic that isn't in the map still has to lead somewhere.
                if let Target::Place { file, anchor: Some(_) } = r.target(path)
                    && is_topic(&file, None)
                    && self.loader.files.is_file(&file)
                {
                    self.note_ids(&file);
                }
            }
            self.project.sources.push((file.source.clone(), references));
        }
        self.project.problems.append(&mut self.loader.problems);
    }
}

fn is_topic(file: &Path, format: Option<&str>) -> bool {
    match format {
        Some(f) => f == "dita",
        None => matches!(extension(file).as_str(), "dita" | "xml"),
    }
}

/// An element that is a topic, by its name or by what its class says it's made from.
fn is_topic_element(el: &El) -> bool {
    const TOPICS: [&str; 7] = ["topic", "concept", "task", "reference", "troubleshooting", "glossentry", "glossgroup"];
    TOPICS.contains(&el.name()) || el.attr("class").is_some_and(|c| c.contains(" topic/topic "))
}

/// The folder that holds all of the files.
pub fn common_folder(files: &[PathBuf]) -> Option<PathBuf> {
    let mut common = folder(files.first()?).to_path_buf();
    for file in files {
        while !file.starts_with(&common) {
            common.pop();
        }
    }
    Some(common)
}

impl<'a> Render<'a> for Dita<'a> {
    fn loader(&mut self) -> &mut Loader<'a> {
        &mut self.loader
    }

    fn anchor(&mut self, el: &El) -> Option<String> {
        // What comes in through a conref keeps the ids of the place it came from out of this page.
        if !self.conrefs.is_empty() {
            return None;
        }
        let id = el.filled("id")?;
        let topic = std::iter::successors(el.parent(), El::parent).find(is_topic_element);
        Some(match topic {
            Some(t) => format!("{}__{id}", t.attr("id").unwrap_or_default()),
            None => id,
        })
    }

    fn block(&mut self, el: &El, level: u8) -> Option<Vec<Block>> {
        let id = self.anchor(el);
        if self.has_conref(el) {
            let done = self.through_conref(el, |d, e| d.block(e, level));
            return match done {
                Some(Some(mut blocks)) => {
                    if let Some(first) = blocks.first_mut() {
                        first.id = first.id.take().or(id);
                    }
                    Some(blocks)
                }
                Some(None) => None,
                None => Some(vec![]),
            };
        }
        let kind = match el.name() {
            "p" | "shortdesc" | "cmd" | "sectiondesc" | "glossdef" if self.only_inline(el) => BlockKind::Para(self.inlines(el)),
            "p" | "abstract" | "shortdesc" | "cmd" | "bodydiv" | "sectiondiv" | "div" | "info" | "stepresult" | "stepxmp"
            | "steptroubleshooting" | "tutorialinfo" | "itemgroup" | "glossdef" | "desc" | "figgroup"
            | "example-content" | "body" | "conbody" | "taskbody" | "refbody" | "troublebody" | "conbodydiv" | "refbodydiv"
            | "troubleSolution" | "responsibleParty" => BlockKind::Group(self.flow(el, level)),
            "section" | "example" | "prereq" | "context" | "result" | "postreq" | "refsyn" | "condition" | "cause"
            | "remedy" | "steps-informal" | "tasktroubleshooting" => {
                let (title, mut body) = self.titled(el, level + 1);
                if let Some(title) = title {
                    body.insert(0, Block::with_id(id, BlockKind::Heading(level + 1, title)));
                    return Some(body);
                }
                BlockKind::Group(body)
            }
            "ul" | "sl" | "choices" | "steps-unordered" => self.list(el, None, level),
            "ol" | "steps" | "substeps" => self.list(el, Some(1), level),
            "dl" | "parml" => self.definitions(el, level),
            "pre" | "codeblock" | "msgblock" | "screen" | "lines" => self.code(el),
            "lq" => BlockKind::Quote(self.flow(el, level)),
            "note" | "hazardstatement" => {
                let kind = match el.filled("type").as_deref() {
                    None => if el.name() == "note" { "note".into() } else { "warning".into() },
                    Some("other") => el.filled("othertype").unwrap_or("note".into()).to_lowercase(),
                    Some(kind) => kind.to_lowercase(),
                };
                let title = Some(vec![Inline::Text(capitalized(&kind))]);
                BlockKind::Admonition { kind, title, body: self.flow(el, level) }
            }
            "messagepanel" | "howtoavoid" => BlockKind::Group(self.flow(el, level)),
            "typeofhazard" | "consequence" => BlockKind::Para(self.inlines(el)),
            "syntaxdiagram" => {
                self.loader.report(el, Severity::NotYet, "<syntaxdiagram> is shown as its words, without its layout");
                BlockKind::Para(vec![Inline::Text(self.loader.words(el))])
            }
            "glossBody" => BlockKind::Definitions(self.gloss_details(el)),
            "fig" | "equation-figure" | "imagemap" => {
                let (title, body) = self.titled(el, level);
                BlockKind::Figure { title, body }
            }
            "table" => return Some(vec![self.cals_table(el, level)]),
            "simpletable" | "choicetable" | "properties" => self.simple_table(el, level),
            "image" if el.attr("placement").as_deref() == Some("break") => BlockKind::Para(self.inline(el)),
            // notes to the people writing, and what only a program reads
            "draft-comment" | "required-cleanup" | "data" | "data-about" | "metadata" | "titlealts" | "prolog"
            | "indexterm" | "index-base" => return Some(vec![]),
            "object" | "svg-container" | "mathml" | "foreign" | "unknown" | "equation-block" | "video" | "audio" => {
                self.loader.report(el, Severity::NotYet, format!("<{}> isn't supported, so it's missing from the page", el.name()));
                return Some(vec![]);
            }
            _ => return None,
        };
        Some(vec![Block::with_id(id, kind)])
    }

    fn inline(&mut self, el: &El) -> Inlines {
        if self.has_conref(el) {
            return self.through_conref(el, |d, e| d.inline(e)).unwrap_or_default();
        }
        let mut out: Inlines = self.anchor(el).map(Inline::Anchor).into_iter().collect();
        let name = el.name();
        match name {
            "xref" | "link" => {
                out.extend(self.xref(el));
                return out;
            }
            "image" => {
                let alt = self.loader.child(el, &["alt"]).map(|a| self.loader.words(&a)).or(el.attr("alt"));
                if let Some(to) = self.link(el) {
                    out.push(Inline::Image { to, alt: alt.unwrap_or_default() });
                }
                return out;
            }
            "fn" => {
                out.push(Inline::Footnote(self.flow(el, 1)));
                return out;
            }
            "tm" => {
                out.extend(self.inlines(el));
                out.push(Inline::Text(match el.attr("tmtype").as_deref() {
                    Some("reg") => "®",
                    Some("service") => "℠",
                    _ => "™",
                }.into()));
                return out;
            }
            "coderef" => {
                if let Some(Target::Place { file, anchor }) = self.link(el) {
                    if anchor.is_some() {
                        self.loader.report(el, Severity::NotYet, "Only a whole file can be shown, not some of its lines");
                    }
                    if let Ok(source) = self.loader.files.read(&file) {
                        out.push(Inline::Text(source.text.trim_end().replace("\r\n", "\n")));
                    }
                }
                return out;
            }
            "menucascade" => {
                for (i, e) in self.loader.children(el).iter().enumerate() {
                    if i > 0 {
                        out.push(Inline::Text(" > ".into()));
                    }
                    out.extend(self.inline(e));
                }
                return out;
            }
            "indexterm" | "index-base" | "data" | "data-about" | "draft-comment" | "required-cleanup" | "alt"
            | "longdescref" | "sort-as" | "titlealts" => return vec![],
            _ => {}
        }
        let mut body = self.inlines(el);
        if let Some(keyref) = el.filled("keyref")
            && let Some(key) = self.key(el, &keyref)
        {
            if plain(&body).is_empty() {
                body = self.key_text(&key).unwrap_or_default();
            }
            let target = self.link(el);
            if plain(&body).is_empty()
                && let Some(Target::Place { file, anchor }) = &target
            {
                body = self.title_at(file, anchor.as_deref()).unwrap_or_default();
            }
            if let Some(to) = target.filter(|_| self.titles == 0) {
                body = vec![Inline::Link { to, body }];
            }
        }
        let wrapped = |mark: (&str, &str), mut body: Inlines| {
            body.insert(0, Inline::Text(mark.0.into()));
            body.push(Inline::Text(mark.1.into()));
            body
        };
        let (style, body) = match name {
            "b" | "strong" => (Style::Strong, body),
            "i" | "em" | "term" => (Style::Emphasis, body),
            "cite" => (Style::Cite, body),
            "u" => (Style::Underline, body),
            "line-through" => (Style::Strike, body),
            "sub" => (Style::Subscript, body),
            "sup" => (Style::Superscript, body),
            "q" => (Style::Quote, body),
            "uicontrol" | "wintitle" => (Style::Interface, body),
            "shortcut" => (Style::Key, body),
            "varname" => (Style::Placeholder, body),
            "tt" | "codeph" | "cmdname" | "filepath" | "userinput" | "systemoutput" | "option" | "parmname" | "apiname"
            | "msgph" | "msgnum" | "synph" | "markupname" | "xmlnsname" => (Style::Code, body),
            "xmlelement" => (Style::Code, wrapped(("<", ">"), body)),
            "xmlatt" => (Style::Code, wrapped(("@", ""), body)),
            "xmlpi" => (Style::Code, wrapped(("<?", "?>"), body)),
            "textentity" | "numcharref" => (Style::Code, wrapped(("&", ";"), body)),
            "parameterentity" => (Style::Code, wrapped(("%", ";"), body)),
            _ => {
                const QUIET: [&str; 14] = [
                    "ph", "keyword", "text", "abbreviated-form", "state", "boolean", "overline", "kwd", "var", "sep",
                    "delim", "oper", "div", "linktext",
                ];
                if !QUIET.contains(&name) && el.attr("class").is_none() && self.unknown.insert(name.to_string()) {
                    let message = format!("Frames doesn't know <{name}>, so its text is shown without any style");
                    self.loader.report(el, Severity::NotYet, message);
                }
                out.extend(body);
                return out;
            }
        };
        out.push(Inline::Styled(style, body));
        out
    }
}

impl Dita<'_> {
    /// Has an element nothing in it that needs a block of its own? A DITA paragraph can hold a list.
    fn only_inline(&mut self, el: &El) -> bool {
        const BLOCKS: [&str; 22] = [
            "p", "ul", "ol", "sl", "dl", "parml", "pre", "codeblock", "msgblock", "screen", "lines", "lq", "note", "fig",
            "table", "simpletable", "object", "choices", "properties", "choicetable", "div", "syntaxdiagram",
        ];
        !self.loader.children(el).iter().any(|c| {
            BLOCKS.contains(&c.name()) || (c.name() == "image" && c.attr("placement").as_deref() == Some("break"))
        })
    }
}

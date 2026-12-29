//! What DITA and DocBook share: loading XML files, entities and XInclude, finding references, and tables.

use crate::doc::*;
use crate::files::{Files, Source};
use crate::paths::{self, extension};
use crate::project::{Problem, Severity};
use crate::reference::{Reference, Role, Target, Written};
use crate::xml::{self, Document, Kind, NodeId, TOP, leading_name, split_name};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub const DOCBOOK: &str = "http://docbook.org/ns/docbook";
const XINCLUDE: &str = "http://www.w3.org/2001/XInclude";
const XLINK: &str = "http://www.w3.org/1999/xlink";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Vocabulary {
    DitaMap,
    DitaTopic,
    DocBook,
}

/// The vocabulary a file is written in, from its extension or its root element.
pub fn vocabulary(path: &Path, text: &str) -> Option<Vocabulary> {
    match extension(path).as_str() {
        "ditamap" => Some(Vocabulary::DitaMap),
        "dita" => Some(Vocabulary::DitaTopic),
        "xml" | "dbk" | "docbook" | "db" => vocabulary_of(&xml::parse(text)),
        _ => None,
    }
}

fn vocabulary_of(doc: &Document) -> Option<Vocabulary> {
    let root = doc.root()?;
    let (prefix, name) = split_name(&doc.element(root)?.name);
    if doc.namespace(root, prefix) == Some(DOCBOOK) {
        return Some(Vocabulary::DocBook);
    }
    if doc.namespace(root, prefix).is_some() {
        return None;
    }
    let public = doc.doctype().and_then(|d| d.public_id.as_deref()).unwrap_or("");
    let class = doc.attribute(root, "class").map_or("", |a| &a.value);
    let dita = public.contains("DITA") || class.contains(" topic/") || class.contains(" map/");
    // "reference" is a name in both; only DocBook has it without a DITA doctype, class or body
    let body = |id: &NodeId| doc.nodes[*id].name().ends_with("body");
    match name {
        "map" | "bookmap" | "subjectScheme" => Some(Vocabulary::DitaMap),
        _ if class.contains(" map/") => Some(Vocabulary::DitaMap),
        _ if dita => Some(Vocabulary::DitaTopic),
        "concept" | "task" | "glossentry" | "troubleshooting" | "dita" if doc.attribute(root, "id").is_some() || name == "dita" => {
            Some(Vocabulary::DitaTopic)
        }
        "topic" | "reference" if doc.nodes[root].children.iter().any(body) => Some(Vocabulary::DitaTopic),
        "set" | "book" | "part" | "preface" | "chapter" | "appendix" | "article" | "reference" | "refentry" | "glossary"
        | "bibliography" | "colophon" | "dedication" | "section" | "sect1" | "sect2" | "sect3" | "bookinfo" => {
            Some(Vocabulary::DocBook)
        }
        _ => None,
    }
}

// --- Entities ---------------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum Entity {
    Text(String),
    File(PathBuf),
}

pub type Entities = HashMap<String, Entity>;

enum Declaration {
    Entity { parameter: bool, name: String, value: Value },
    /// `%name;`
    Use(String),
}

enum Value {
    Text(String),
    File { address: String, span: Range<usize>, quote: char, data: bool },
}

/// Reads the entity declarations of a DTD, or of the part of one inside a DOCTYPE.
fn declarations(text: &str) -> Vec<Declaration> {
    let mut out = vec![];
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let rest = &text[i..];
        let skip = |end: &str| rest.find(end).map_or(rest.len(), |n| n + end.len());
        if rest.starts_with("<!--") {
            i += skip("-->");
        } else if rest.starts_with("<?") {
            i += skip("?>");
        } else if rest.starts_with("<![INCLUDE[") {
            i += "<![INCLUDE[".len();
        } else if rest.starts_with("<![") {
            i += skip("]]>");
        } else if c == '%' {
            let name = leading_name(&rest[1..]);
            if !name.is_empty() && rest[1 + name.len()..].starts_with(';') {
                out.push(Declaration::Use(name.to_string()));
            }
            i += 1 + name.len();
        } else if rest.starts_with("<!ENTITY") {
            let (declaration, length) = entity(rest, i);
            out.extend(declaration);
            i += length;
        } else if rest.starts_with("<!") {
            i += skip(">");
        } else {
            i += c.len_utf8();
        }
    }
    out
}

/// One `<!ENTITY ...>`, and its length.
fn entity(text: &str, start: usize) -> (Option<Declaration>, usize) {
    let mut words: Vec<&str> = vec![];
    let mut strings: Vec<(Range<usize>, char)> = vec![];
    let mut i = "<!ENTITY".len();
    while let Some(c) = text[i..].chars().next() {
        match c {
            '>' => {
                i += 1;
                break;
            }
            '"' | '\'' => {
                let end = text[i + 1..].find(c).map_or(text.len(), |n| i + 1 + n);
                strings.push((i + 1..end, c));
                i = (end + 1).min(text.len());
            }
            c if c.is_whitespace() => i += 1,
            _ => {
                let end = text[i..].find(|c: char| c.is_whitespace() || "\"'>".contains(c)).map_or(text.len(), |n| i + n);
                words.push(&text[i..end]);
                i = end;
            }
        }
    }
    let parameter = words.first() == Some(&"%");
    if parameter {
        words.remove(0);
    }
    let declaration = words.first().zip(strings.last()).map(|(name, (span, quote))| {
        let raw = &text[span.clone()];
        let value = if words[1..].iter().any(|w| matches!(*w, "SYSTEM" | "PUBLIC")) {
            let span = start + span.start..start + span.end;
            Value::File { address: raw.to_string(), span, quote: *quote, data: words.contains(&"NDATA") }
        } else {
            Value::Text(character_references(raw))
        };
        Declaration::Entity { parameter, name: name.to_string(), value }
    });
    (declaration, i)
}

/// A declaration's own character references count when it's read; its entity references when it's used.
fn character_references(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(n) = rest.find("&#") {
        out.push_str(&rest[..n]);
        let end = rest[n..].find(';').map_or(rest.len(), |e| n + e + 1);
        out.push_str(&xml::unescape(&rest[n..end], false).0);
        rest = &rest[end..];
    }
    out + rest
}

/// Characters DocBook 4's DTD gives names to. The DTD itself isn't read, and these are the ones people use.
const NAMED: [(&str, &str); 26] = [
    ("nbsp", "\u{A0}"), ("mdash", "—"), ("ndash", "–"), ("hellip", "…"), ("lsquo", "‘"), ("rsquo", "’"), ("ldquo", "“"),
    ("rdquo", "”"), ("laquo", "«"), ("raquo", "»"), ("bull", "•"), ("middot", "·"), ("copy", "©"), ("reg", "®"),
    ("trade", "™"), ("deg", "°"), ("plusmn", "±"), ("times", "×"), ("divide", "÷"), ("frac12", "½"), ("micro", "µ"),
    ("sect", "§"), ("para", "¶"), ("rarr", "→"), ("larr", "←"), ("euro", "€"),
];

// --- Loading ----------------------------------------------------------------------------------------------------

/// A file, or the text of an entity.
#[derive(Debug)]
pub struct XmlFile {
    pub source: Rc<Source>,
    pub doc: Document,
    pub entities: Rc<Entities>,
    /// An entity's text: places in it aren't places in the file.
    pub entity_text: bool,
    /// Part of another file, through an entity, so its namespaces can be declared there.
    pub fragment: bool,
}

/// An element, in the file it's written in.
#[derive(Debug, Clone)]
pub struct El {
    pub file: Rc<XmlFile>,
    pub id: NodeId,
    /// The files it was reached through, to notice one that includes itself.
    trail: Rc<Vec<PathBuf>>,
}

/// Tells one element from another: its file and its place in it.
pub type Key = (*const XmlFile, NodeId);

#[derive(Debug, Clone)]
pub enum Content {
    El(El),
    Text(String),
}

impl El {
    pub fn path(&self) -> &Path {
        &self.file.source.path
    }

    pub fn name(&self) -> &str {
        split_name(self.file.doc.nodes[self.id].name()).1
    }

    pub fn at(&self) -> usize {
        if self.file.entity_text { 0 } else { self.file.doc.nodes[self.id].span.start }
    }

    /// Which element it is, whichever way it was reached.
    pub fn key(&self) -> Key {
        (Rc::as_ptr(&self.file), self.id)
    }

    /// An attribute's value, with entities worked out.
    pub fn attr(&self, name: &str) -> Option<String> {
        let value = &self.file.doc.attribute(self.id, name)?.value;
        Some(expand(value, &self.file.entities, 0))
    }

    /// An attribute that has something in it.
    pub fn filled(&self, name: &str) -> Option<String> {
        self.attr(name).filter(|v| !v.trim().is_empty())
    }

    /// The element this one is in, within the same file.
    pub fn parent(&self) -> Option<El> {
        let parent = self.with(self.file.doc.nodes[self.id].parent);
        (parent.id != self.id && parent.id != TOP).then_some(parent)
    }

    fn in_namespace(&self, namespace: &str) -> bool {
        let prefix = split_name(self.file.doc.nodes[self.id].name()).0;
        self.file.doc.namespace(self.id, prefix) == Some(namespace)
    }

    pub fn with(&self, id: NodeId) -> El {
        El { id, ..self.clone() }
    }
}

fn expand(value: &str, entities: &Entities, depth: usize) -> String {
    let mut out = String::new();
    let mut at = 0;
    for (span, name) in xml::declared_entities(value) {
        if let Some(Entity::Text(text)) = entities.get(name).filter(|_| depth < 8 && out.len() < 100_000) {
            out.push_str(&value[at..span.start]);
            out.push_str(&expand(&xml::unescape(text, true).0, entities, depth + 1));
            at = span.end;
        }
    }
    out + &value[at..]
}

pub struct Loader<'a> {
    pub files: &'a Files,
    loaded: HashMap<PathBuf, Option<Rc<XmlFile>>>,
    texts: HashMap<(*const Entities, String), Rc<XmlFile>>,
    /// How many entities have been put in, to stop a file made to never end.
    used: usize,
    /// How many times something that belongs in a file couldn't be put there.
    pub gaps: usize,
    pub problems: Vec<Problem>,
}

const MOST_ENTITIES: usize = 200_000;
/// How many elements deep a file may go. Real ones stay far below this, and following a deeper one takes more memory
/// than a thread has.
const DEEPEST: usize = 200;

impl<'a> Loader<'a> {
    pub fn new(files: &'a Files) -> Self {
        Loader { files, loaded: HashMap::new(), texts: HashMap::new(), used: 0, gaps: 0, problems: vec![] }
    }

    /// Before going through the files again: what was put in place before doesn't count.
    pub fn begin_again(&mut self) {
        self.used = 0;
    }

    pub fn report(&mut self, el: &El, severity: Severity, message: impl Into<String>) {
        self.report_at(&el.file.source, el.at(), severity, message);
    }

    pub fn report_at(&mut self, source: &Source, at: usize, severity: Severity, message: impl Into<String>) {
        let place = Some(source.line_column(at));
        self.problems.push(Problem { file: source.path.clone(), place, severity, message: message.into() });
    }

    /// Every file read so far.
    pub fn all(&self) -> Vec<Rc<XmlFile>> {
        let mut all: Vec<_> = self.loaded.values().flatten().cloned().collect();
        all.sort_by(|a, b| a.source.path.cmp(&b.source.path));
        all
    }

    /// The root element of a file. None when it can't be read; that has been reported, except for a missing file,
    /// which is a problem of whatever refers to it.
    pub fn root(&mut self, path: &Path) -> Option<El> {
        let file = self.file(path, None)?;
        let id = file.doc.root()?;
        Some(El { file, id, trail: Rc::new(vec![path.into()]) })
    }

    fn file(&mut self, path: &Path, part_of: Option<&Rc<Entities>>) -> Option<Rc<XmlFile>> {
        if let Some(file) = self.loaded.get(path) {
            return file.clone();
        }
        let file = match self.files.read(path) {
            Ok(source) => {
                let file = self.parse(source, part_of);
                let mut depths = vec![0; file.doc.nodes.len()];
                // a node comes after the one it's in
                let deep = (1..depths.len()).find(|&i| {
                    depths[i] = depths[file.doc.nodes[i].parent] + 1;
                    depths[i] > DEEPEST
                });
                if let Some(id) = deep {
                    let message = format!("Elements go more than {DEEPEST} deep here, which is more than Frames follows");
                    self.report_at(&file.source, file.doc.nodes[id].span.start, Severity::Error, message);
                }
                deep.is_none().then_some(file)
            }
            Err(crate::files::ReadError::Missing) => None,
            Err(e) => {
                let message = markdown_capital(&e.to_string());
                self.problems.push(Problem { file: path.into(), place: None, severity: Severity::Error, message });
                None
            }
        };
        self.loaded.insert(path.into(), file.clone());
        file
    }

    fn parse(&mut self, source: Rc<Source>, part_of: Option<&Rc<Entities>>) -> Rc<XmlFile> {
        let doc = if part_of.is_some() { xml::parse_fragment(&source.text) } else { xml::parse(&source.text) };
        for mistake in &doc.errors {
            self.report_at(&source, mistake.at, Severity::Error, mistake.message.clone());
        }
        let mut entities = part_of.map_or_else(HashMap::new, |e| (**e).clone());
        // Something may be declared where Frames doesn't look, so a missing entity isn't surely a mistake.
        let mut unseen = part_of.is_some();
        if let Some(doctype) = doc.doctype() {
            unseen |= doctype.system_id.is_some();
            if let Some(subset) = &doctype.subset {
                let mut parameters = HashMap::new();
                let text = &source.text[subset.clone()];
                self.declare(text, &source.path, &mut entities, &mut parameters, &mut unseen, 0);
            }
        }
        for (i, node) in doc.nodes.iter().enumerate() {
            let used: Vec<(usize, &str)> = match &node.kind {
                Kind::Entity(name) => vec![(node.span.start, name.as_str())],
                Kind::Element(e) => e.attributes.iter().flat_map(|a| {
                    let raw = &source.text[a.value_span.clone()];
                    xml::declared_entities(raw).map(|(s, n)| (a.value_span.start + s.start, n)).collect::<Vec<_>>()
                }).collect(),
                _ => continue,
            };
            debug_assert!(i > 0);
            for (at, name) in used {
                if entities.contains_key(name) || (unseen && NAMED.iter().any(|(n, _)| *n == name)) {
                    continue;
                }
                let (severity, message) = if unseen {
                    (Severity::NotYet, format!("&{name}; isn't declared in the files Frames reads, so its text is missing"))
                } else {
                    (Severity::Error, format!("&{name}; isn't declared"))
                };
                self.report_at(&source, at, severity, message);
            }
        }
        Rc::new(XmlFile { source, doc, entities: Rc::new(entities), entity_text: false, fragment: part_of.is_some() })
    }

    /// Takes in a DTD's entity declarations. The first one of a name counts.
    fn declare(
        &mut self,
        text: &str,
        path: &Path,
        entities: &mut Entities,
        parameters: &mut Entities,
        unseen: &mut bool,
        depth: usize,
    ) {
        for declaration in declarations(text) {
            match declaration {
                Declaration::Entity { parameter, name, value } => {
                    let entity = match value {
                        Value::Text(text) => Entity::Text(text),
                        Value::File { data: true, .. } => continue,
                        Value::File { address, .. } if paths::has_scheme(&address) => continue,
                        Value::File { address, .. } => {
                            Entity::File(paths::normalize(&paths::folder(path).join(paths::percent_decode(&address))))
                        }
                    };
                    if parameter { &mut *parameters } else { &mut *entities }.entry(name).or_insert(entity);
                }
                Declaration::Use(name) => match parameters.get(&name).cloned().filter(|_| depth < 16) {
                    Some(Entity::Text(t)) => self.declare(&t, path, entities, parameters, unseen, depth + 1),
                    Some(Entity::File(f)) => match self.files.read(&f) {
                        Ok(s) => self.declare(&s.text, &f, entities, parameters, unseen, depth + 1),
                        Err(e) => {
                            *unseen = true;
                            let message = format!("The entities in {} are missing: {e}", f.display());
                            self.problems.push(Problem { file: path.into(), place: None, severity: Severity::Error, message });
                        }
                    },
                    None => *unseen = true,
                },
            }
        }
    }

    /// What is inside an element, with entities and included files put in place. Comments and processing
    /// instructions are left out.
    pub fn content(&mut self, el: &El) -> Vec<Content> {
        let mut out = vec![];
        for &id in &el.file.doc.nodes[el.id].children {
            self.add_content(&el.with(id), &mut out);
        }
        out
    }

    fn add_content(&mut self, at: &El, out: &mut Vec<Content>) {
        match &at.file.doc.nodes[at.id].kind {
            Kind::Text(t) | Kind::CData(t) => out.push(Content::Text(t.clone())),
            Kind::Element(_) if at.name() == "include" && at.in_namespace(XINCLUDE) => self.include(at, out),
            Kind::Element(_) => out.push(Content::El(at.clone())),
            Kind::Entity(name) => self.entity(at, name, out),
            _ => {}
        }
    }

    /// How many elements there are inside an element before a place in its file.
    pub fn elements_before(&mut self, el: &El, place: usize) -> usize {
        let mut out = vec![];
        for &id in &el.file.doc.nodes[el.id].children {
            if el.file.doc.nodes[id].span.end <= place {
                self.add_content(&el.with(id), &mut out);
            }
        }
        out.iter().filter(|c| matches!(c, Content::El(_))).count()
    }

    /// Reports something that should have been put in place here, and wasn't.
    fn gap(&mut self, at: &El, severity: Severity, message: impl Into<String>) {
        self.gaps += 1;
        self.report(at, severity, message);
    }

    fn entity(&mut self, at: &El, name: &str, out: &mut Vec<Content>) {
        self.used += 1;
        if self.used == MOST_ENTITIES {
            self.gap(at, Severity::Error, "The entities here put in more text than Frames will follow");
        }
        if self.used >= MOST_ENTITIES {
            self.gaps += 1;
            return;
        }
        let mut trail = at.trail.clone();
        let file = match at.file.entities.get(name) {
            None => {
                let known = NAMED.iter().find(|(n, _)| *n == name);
                self.gaps += usize::from(known.is_none());
                return out.push(Content::Text(known.map_or(format!("&{name};"), |(_, c)| c.to_string())));
            }
            Some(Entity::Text(text)) => {
                // an entity's text has no path of its own, but it can contain itself just the same
                let step = PathBuf::from(format!("&{name};"));
                if trail.contains(&step) {
                    return self.gap(at, Severity::Error, format!("&{name}; contains itself"));
                }
                Rc::make_mut(&mut trail).push(step);
                let key = (Rc::as_ptr(&at.file.entities), name.to_string());
                let entities = at.file.entities.clone();
                let source = at.file.source.clone();
                let make = || Rc::new(XmlFile { source, doc: xml::parse_fragment(text), entities, entity_text: true, fragment: true });
                self.texts.entry(key).or_insert_with(make).clone()
            }
            Some(Entity::File(path)) => {
                if trail.contains(path) {
                    return self.gap(at, Severity::Error, format!("{} includes itself", path.display()));
                }
                Rc::make_mut(&mut trail).push(path.clone());
                let Some(file) = self.file(path, Some(&at.file.entities)) else {
                    let message = format!("&{name}; stands for {}, which can't be read", path.display());
                    return self.gap(at, Severity::Error, message);
                };
                file
            }
        };
        let top = El { file, id: TOP, trail };
        out.extend(self.content(&top));
    }

    fn include(&mut self, at: &El, out: &mut Vec<Content>) {
        let Some(reference) = include_reference(&at.file.doc, at.id) else {
            if at.attr("href").is_none() {
                self.gap(at, Severity::NotYet, "Including part of the same file isn't supported");
            }
            self.gaps += 1;
            return;
        };
        let Some(path) = reference.file(at.path()) else {
            return self.gap(at, Severity::NotYet, "Frames doesn't include files from the web");
        };
        if !self.files.is_file(&path) {
            let kids = at.file.doc.nodes[at.id].children.clone();
            if let Some(fallback) = kids.into_iter().map(|id| at.with(id)).find(|k| k.name() == "fallback") {
                out.extend(self.content(&fallback));
            } else {
                self.gaps += 1;
            }
            return;
        }
        if at.attr("parse").as_deref() == Some("text") {
            if let Ok(source) = self.files.read(&path) {
                out.push(Content::Text(source.text.replace("\r\n", "\n")));
            }
            return;
        }
        if at.trail.contains(&path) {
            return self.gap(at, Severity::Error, format!("{} includes itself", path.display()));
        }
        let Some(mut el) = self.root(&path) else {
            self.gaps += 1;
            return;
        };
        let mut trail = (*at.trail).clone();
        trail.push(path);
        el.trail = Rc::new(trail);
        if let Some(pointer) = at.filled("xpointer").or(at.filled("fragid")) {
            let id = pointer.strip_prefix("element(").and_then(|p| p.strip_suffix(')')).unwrap_or(&pointer);
            let found = (0..el.file.doc.nodes.len()).map(|n| el.with(n)).find(|e| id_of(e).as_deref() == Some(id));
            match found {
                Some(e) => el = e,
                None if id.contains('(') => {
                    return self.gap(at, Severity::NotYet, format!("The xpointer {pointer} isn't supported, only an id"));
                }
                None => return self.gap(at, Severity::Error, format!("There's no element with the id {id} to include")),
            }
        }
        out.push(Content::El(el));
    }

    /// The elements inside an element.
    pub fn children(&mut self, el: &El) -> Vec<El> {
        self.content(el).into_iter().filter_map(|c| match c {
            Content::El(e) => Some(e),
            Content::Text(_) => None,
        }).collect()
    }

    pub fn child(&mut self, el: &El, names: &[&str]) -> Option<El> {
        self.children(el).into_iter().find(|e| names.contains(&e.name()))
    }

    /// The words in an element.
    pub fn words(&mut self, el: &El) -> String {
        let mut out = String::new();
        self.add_words(el, &mut out);
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn add_words(&mut self, el: &El, out: &mut String) {
        for c in self.content(el) {
            match c {
                Content::Text(t) => out.push_str(&t),
                Content::El(e) => self.add_words(&e, out),
            }
        }
    }
}

fn markdown_capital(text: &str) -> String {
    crate::formats::markdown::capitalized(text)
}

/// `xml:id`, or the `id` of DITA and older DocBook.
pub fn id_of(el: &El) -> Option<String> {
    el.filled("xml:id").or(el.filled("id"))
}

// --- References -------------------------------------------------------------------------------------------------

/// What an XML file, or a file of entities, refers to.
pub fn references(source: &Source) -> Vec<Reference> {
    if matches!(extension(&source.path).as_str(), "ent" | "dtd" | "mod") {
        return entity_references(&source.text, 0);
    }
    let doc = xml::parse(&source.text);
    let known = match extension(&source.path).as_str() {
        "ditamap" => Some(Vocabulary::DitaMap),
        "dita" => Some(Vocabulary::DitaTopic),
        _ => vocabulary_of(&doc),
    };
    match known {
        Some(v) => references_in(&doc, &source.text, v),
        // A file DocBook takes in through an entity can start with anything.
        None if source.text.contains(XINCLUDE) || doc.doctype().is_some_and(|d| d.subset.is_some()) => {
            references_in(&doc, &source.text, Vocabulary::DocBook)
        }
        None => vec![],
    }
}

fn entity_references(text: &str, start: usize) -> Vec<Reference> {
    declarations(text).into_iter().filter_map(|d| match d {
        Declaration::Entity { value: Value::File { address, span, quote, .. }, .. } => Some(Reference {
            role: Role::Include,
            value: address,
            span: start + span.start..start + span.end,
            written: Written::Entity(quote),
            base: None,
        }),
        _ => None,
    }).collect()
}

pub fn references_in(doc: &Document, text: &str, vocabulary: Vocabulary) -> Vec<Reference> {
    let mut out = vec![];
    if let Some(subset) = doc.doctype().and_then(|d| d.subset.clone()) {
        out.extend(entity_references(&text[subset.clone()], subset.start));
    }
    for id in 0..doc.nodes.len() {
        if doc.element(id).is_none() {
            continue;
        }
        match vocabulary {
            Vocabulary::DocBook => docbook_references(doc, id, &mut out),
            _ => dita_references(doc, id, vocabulary == Vocabulary::DitaMap, &mut out),
        }
        out.extend(include_reference(doc, id));
    }
    out
}

fn from_attribute(doc: &Document, id: NodeId, name: &str, role: Role) -> Option<Reference> {
    let a = doc.attribute(id, name).filter(|a| !a.value.trim().is_empty())?;
    // An address with an entity in it can't be worked out here, and changing it would lose the entity.
    let written = if xml::declared_entities(&a.value).next().is_some() { Written::Unknown } else { Written::XmlAddress(a.quote) };
    Some(Reference { role, value: a.value.clone(), span: a.value_span.clone(), written, base: None })
}

fn include_reference(doc: &Document, id: NodeId) -> Option<Reference> {
    let (prefix, name) = split_name(&doc.element(id)?.name);
    if name != "include" || doc.namespace(id, prefix) != Some(XINCLUDE) {
        return None;
    }
    let text = doc.attribute(id, "parse").is_some_and(|a| a.value == "text");
    let fallback = doc.nodes[id].children.iter().any(|&c| split_name(doc.nodes[c].name()).1 == "fallback");
    from_attribute(doc, id, "href", if fallback {
        Role::OptionalInclude
    } else if text {
        Role::Text
    } else {
        Role::Include
    })
}

fn dita_references(doc: &Document, id: NodeId, in_map: bool, out: &mut Vec<Reference>) {
    let name = split_name(doc.nodes[id].name()).1;
    let scope = doc.attribute(id, "scope").map_or("", |a| &a.value);
    if !matches!(scope, "external" | "peer") {
        let role = match name {
            "image" | "hazardsymbol" => Role::Image,
            "coderef" | "svgref" | "mathmlref" | "ditavalref" => Role::Text,
            "xref" | "link" | "data" | "data-about" | "lq" | "author" | "source" => Role::Link,
            _ if in_map => Role::Tree,
            _ => Role::Link,
        };
        out.extend(from_attribute(doc, id, "href", role));
    }
    out.extend(from_attribute(doc, id, "conref", Role::Include));
    // The end of a range that starts with a conkeyref: the key says which file, and any file named here is ignored.
    if doc.attribute(id, "conkeyref").is_none() {
        out.extend(from_attribute(doc, id, "conrefend", Role::Include));
    }
}

fn docbook_references(doc: &Document, id: NodeId, out: &mut Vec<Reference>) {
    let name = split_name(doc.nodes[id].name()).1;
    if let Some(r) = from_attribute(doc, id, "fileref", if name == "textdata" { Role::Text } else { Role::Image }) {
        // Older DocBook lets a stylesheet add the extension, so without one the file can't be checked.
        if Path::new(&r.value).extension().is_some() {
            out.push(r);
        }
    }
    if name == "ulink" {
        out.extend(from_attribute(doc, id, "url", Role::Link));
    }
    let link = doc.element(id).and_then(|e| e.attributes.iter().find(|a| {
        let (prefix, local) = split_name(&a.name);
        local == "href" && !prefix.is_empty() && doc.namespace(id, prefix) == Some(XLINK)
    }));
    // "#id" is an id anywhere in the book, not only in this file, so the DocBook reader looks at those.
    if let Some(a) = link.filter(|a| !a.value.starts_with('#')) {
        out.extend(from_attribute(doc, id, &a.name, Role::Link));
    }
}

/// The value of `xlink:href`, whatever prefix the file uses.
pub fn xlink_href(el: &El) -> Option<String> {
    let e = el.file.doc.element(el.id)?;
    let a = e.attributes.iter().find(|a| {
        let (prefix, local) = split_name(&a.name);
        local == "href" && !prefix.is_empty() && el.file.doc.namespace(el.id, prefix) == Some(XLINK)
    })?;
    el.filled(&a.name)
}

/// Where an address written in an element leads.
pub fn target_of(el: &El, address: &str) -> Target {
    let r = Reference { role: Role::Link, value: address.into(), span: 0..0, written: Written::Unknown, base: None };
    r.target(el.path())
}

// --- Turning elements into a document ---------------------------------------------------------------------------

/// What a vocabulary has to say for itself; the rest is the same for both.
pub trait Render<'a> {
    fn loader(&mut self) -> &mut Loader<'a>;
    /// The blocks an element stands for, or None when it's part of a line of text.
    fn block(&mut self, el: &El, level: u8) -> Option<Vec<Block>>;
    fn inline(&mut self, el: &El) -> Inlines;
    /// The id an element gets on its page.
    fn anchor(&mut self, el: &El) -> Option<String>;

    fn inlines(&mut self, el: &El) -> Inlines {
        let content = self.loader().content(el);
        self.inlines_of(content)
    }

    fn inlines_of(&mut self, content: Vec<Content>) -> Inlines {
        let mut out = vec![];
        for c in content {
            match c {
                Content::Text(t) => match out.last_mut() {
                    Some(Inline::Text(before)) => before.push_str(&t),
                    _ => out.push(Inline::Text(t)),
                },
                Content::El(e) => out.extend(self.inline(&e)),
            }
        }
        out
    }

    /// An element's content as blocks. Text beside them becomes a paragraph.
    fn flow(&mut self, el: &El, level: u8) -> Vec<Block> {
        let content = self.loader().content(el);
        self.flow_of(content, level)
    }

    fn flow_of(&mut self, content: Vec<Content>, level: u8) -> Vec<Block> {
        let (mut out, mut line): (Vec<Block>, Inlines) = (vec![], vec![]);
        for c in content {
            match c {
                Content::Text(t) => line.push(Inline::Text(t)),
                Content::El(e) => match self.block(&e, level) {
                    Some(blocks) => {
                        end_line(&mut line, &mut out);
                        out.extend(blocks);
                    }
                    None => line.extend(self.inline(&e)),
                },
            }
        }
        end_line(&mut line, &mut out);
        out
    }

    fn styled(&mut self, el: &El, style: Style) -> Inlines {
        let body = self.inlines(el);
        vec![Inline::Styled(style, body)]
    }

    /// The titled content most containers have: the title apart from the rest.
    fn titled(&mut self, el: &El, level: u8) -> (Option<Inlines>, Vec<Block>) {
        let mut content = self.loader().content(el);
        let at = content.iter().position(|c| matches!(c, Content::El(e) if e.name() == "title"));
        let title = at.map(|i| content.remove(i)).and_then(|c| match c {
            Content::El(e) => Some(self.inlines(&e)),
            Content::Text(_) => None,
        });
        (title, self.flow_of(content, level))
    }

    /// A table in the CALS model, which DITA and DocBook both use: `tgroup`, `row` and `entry`.
    fn cals_table(&mut self, el: &El, level: u8) -> Block {
        let id = self.anchor(el);
        let (mut title, mut head, mut body) = (None, vec![], vec![]);
        for part in self.loader().children(el) {
            match part.name() {
                "title" | "caption" => title = Some(self.inlines(&part)),
                "tgroup" => {
                    let mut columns: Vec<(String, Option<String>)> = vec![];
                    for section in self.loader().children(&part) {
                        match section.name() {
                            "colspec" => columns.push((section.attr("colname").unwrap_or_default(), section.attr("align"))),
                            "thead" => head.extend(self.cals_rows(&section, &columns, true, level)),
                            "tbody" | "tfoot" => body.extend(self.cals_rows(&section, &columns, false, level)),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Block::with_id(id, BlockKind::Table { title, head, body })
    }

    fn cals_rows(&mut self, el: &El, columns: &[(String, Option<String>)], header: bool, level: u8) -> Vec<Row> {
        let rows = self.loader().children(el).into_iter().filter(|r| r.name() == "row");
        rows.collect::<Vec<_>>().iter().map(|row| {
            let column = |name: Option<String>| name.and_then(|n| columns.iter().position(|c| c.0 == n));
            self.loader().children(row).into_iter().enumerate().map(|(i, entry)| {
                let (first, last) = (column(entry.attr("namest")), column(entry.attr("nameend")));
                let wide = first.zip(last).map_or(1, |(a, b)| b.saturating_sub(a) + 1);
                let tall = entry.attr("morerows").and_then(|m| m.parse::<usize>().ok()).unwrap_or(0) + 1;
                let at = column(entry.attr("colname")).or(first).unwrap_or(i);
                let align = entry.attr("align").or(columns.get(at).and_then(|c| c.1.clone()));
                let align = align.and_then(|a| ["left", "center", "right"].into_iter().find(|k| *k == a));
                Cell { columns: wide, rows: tall, align, header, body: self.flow(&entry, level) }
            }).collect()
        }).collect()
    }
}

fn end_line(line: &mut Inlines, out: &mut Vec<Block>) {
    let line = std::mem::take(line);
    if line.iter().any(|i| !matches!(i, Inline::Text(t) if t.trim().is_empty())) {
        out.push(Block::new(BlockKind::Para(line)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loaded(texts: &[(&str, &str)]) -> Files {
        let mut files = Files::new();
        for (path, text) in texts {
            files.set_text(path.into(), text.to_string());
        }
        files
    }

    fn words(files: &Files, path: &str) -> (String, Vec<String>) {
        let mut loader = Loader::new(files);
        let root = loader.root(Path::new(path)).unwrap();
        (loader.words(&root), loader.problems.into_iter().map(|p| p.message).collect())
    }

    #[test]
    fn entities_from_the_file_and_from_other_files() {
        let files = loaded(&[
            ("/p/book.xml", "<!DOCTYPE book SYSTEM 'x.dtd' [<!ENTITY % e SYSTEM 'my.ent'> %e;\
                <!ENTITY name 'late'><!ENTITY one SYSTEM 'one.xml'>]>\
                <book a='&name;'>&name;&mdash;&one; &gone;</book>"),
            ("/p/my.ent", "<!-- x --><!ENTITY name '<b>Fra&#109;es</b> &v;'>\n<!ENTITY v \"1\">"),
            ("/p/one.xml", "<p>one</p> two &v;"),
        ]);
        let (text, problems) = words(&files, "/p/book.xml");
        assert_eq!(text, "Frames 1—one two 1 &gone;");
        assert_eq!(problems, ["&gone; isn't declared in the files Frames reads, so its text is missing"]);
        let r = references(&files.read(Path::new("/p/book.xml")).unwrap());
        assert_eq!(r.iter().map(|r| r.value.as_str()).collect::<Vec<_>>(), ["my.ent", "one.xml"]);
    }

    #[test]
    fn what_contains_itself_ends() {
        let files = loaded(&[
            ("/p/a.xml", "<a xmlns:xi='http://www.w3.org/2001/XInclude'><xi:include href='b.xml'/></a>"),
            ("/p/b.xml", "<b xmlns:xi='http://www.w3.org/2001/XInclude'>b<xi:include href='a.xml'/></b>"),
            ("/p/e.xml", "<!DOCTYPE e [<!ENTITY x 'x&y;'><!ENTITY y 'y&x;'>]><e a='&x;'>&x;</e>"),
        ]);
        let (text, problems) = words(&files, "/p/a.xml");
        assert_eq!((text.as_str(), problems.len()), ("b", 1));
        let (text, problems) = words(&files, "/p/e.xml");
        assert_eq!((text.as_str(), problems.len()), ("xy", 1));
    }

    #[test]
    fn a_file_made_to_never_end_is_stopped() {
        let mut dtd = "<!ENTITY a0 'ha'>".to_string();
        for i in 1..30 {
            dtd += &format!("<!ENTITY a{i} '&a{0};&a{0};&a{0};&a{0};&a{0};&a{0};&a{0};&a{0};&a{0};&a{0};'>", i - 1);
        }
        let files = loaded(&[("/p/a.xml", &format!("<!DOCTYPE a [{dtd}]><a>&a29;</a>"))]);
        assert_eq!(words(&files, "/p/a.xml").1.len(), 1);
    }

    #[test]
    fn includes() {
        let files = loaded(&[
            ("/p/a.xml", "<a xmlns:xi='http://www.w3.org/2001/XInclude'><xi:include href='b.xml' xpointer='two'/>\
                <xi:include href='code.txt' parse='text'/><xi:include href='gone.xml'><xi:fallback>back</xi:fallback></xi:include></a>"),
            ("/p/b.xml", "<b><c xml:id='one'>1</c><c xml:id='two'>2</c></b>"),
            ("/p/code.txt", " <raw> "),
        ]);
        assert_eq!(words(&files, "/p/a.xml"), ("2 <raw> back".to_string(), vec![]));
    }

    #[test]
    fn tells_the_vocabularies_apart() {
        let v = |text: &str| vocabulary(Path::new("x.xml"), text);
        assert_eq!(v("<!DOCTYPE reference PUBLIC '-//OASIS//DTD DITA Reference//EN' 'r.dtd'><reference id='a'/>"), Some(Vocabulary::DitaTopic));
        assert_eq!(v("<reference id='a'><title/><refbody/></reference>"), Some(Vocabulary::DitaTopic));
        assert_eq!(v("<reference id='a'><title/><refentry/></reference>"), Some(Vocabulary::DocBook));
        assert_eq!(v("<topic xmlns='http://docbook.org/ns/docbook'/>"), Some(Vocabulary::DocBook));
        assert_eq!(v("<bookmap/>"), Some(Vocabulary::DitaMap));
        assert_eq!(v("<project/>"), None);
    }
}

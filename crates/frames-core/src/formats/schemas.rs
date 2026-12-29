//! Checks DITA and DocBook files against their schemas, which are built in: nothing is fetched, and a project doesn't
//! have to come with them. The checking itself is in `relaxng.rs`. This finds the schema a file follows, and shows the
//! file to it with its entities and included files in place.

use super::xmlfile::{self, DOCBOOK, El, Loader, Vocabulary, XmlFile};
use crate::files::Files;
use crate::paths;
use crate::project::{Problem, Severity};
use crate::relaxng::{AttributeChoice, Choice, Content, Finding, Item, Name, Schema, Tree, XML};
use crate::xml::{self, Kind, NodeId, split_name};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

/// Every file in `schemas/`, with its text. build.rs makes the list.
const FILES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/schemas.rs"));

const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

fn file(path: &str) -> Option<&'static str> {
    FILES.binary_search_by(|(name, _)| (*name).cmp(path)).ok().map(|i| FILES[i].1)
}

/// A schema by its path in `schemas/`. It's read once, because it remembers what it worked out.
pub fn schema(path: &'static str) -> Rc<RefCell<Schema>> {
    thread_local!(static READ: RefCell<HashMap<&'static str, Rc<RefCell<Schema>>>> = RefCell::default());
    READ.with_borrow_mut(|read| {
        let make = || {
            let schema = Schema::read(path, &|p| file(p).map(String::from));
            Rc::new(RefCell::new(schema.expect("a test reads every schema")))
        };
        read.entry(path).or_insert_with(make).clone()
    })
}

// --- Which schema -----------------------------------------------------------------------------------------------

/// DITA 1.3's document types: what the public id calls it, and its schema.
const DITA: &[(&str, &str)] = &[
    ("Base Map", "dita-1.3/base/rng/basemap.rng"),
    ("Base Topic", "dita-1.3/base/rng/basetopic.rng"),
    ("BookMap", "dita-1.3/bookmap/rng/bookmap.rng"),
    ("DITAVAL", "dita-1.3/ditaval/rng/ditaval.rng"),
    ("Learning Assessment", "dita-1.3/learning/rng/learningAssessment.rng"),
    ("Learning BookMap", "dita-1.3/learning/rng/learningBookmap.rng"),
    ("Learning Content", "dita-1.3/learning/rng/learningContent.rng"),
    ("Learning Group Map", "dita-1.3/learning/rng/learningGroupMap.rng"),
    ("Learning Map", "dita-1.3/learning/rng/learningMap.rng"),
    ("Learning Object Map", "dita-1.3/learning/rng/learningObjectMap.rng"),
    ("Learning Overview", "dita-1.3/learning/rng/learningOverview.rng"),
    ("Learning Plan", "dita-1.3/learning/rng/learningPlan.rng"),
    ("Learning Summary", "dita-1.3/learning/rng/learningSummary.rng"),
    ("Machinery Task", "dita-1.3/machineryIndustry/rng/machineryTask.rng"),
    ("Classification Map", "dita-1.3/subjectScheme/rng/classifyMap.rng"),
    ("Subject Scheme Map", "dita-1.3/subjectScheme/rng/subjectScheme.rng"),
    ("Concept", "dita-1.3/technicalContent/rng/concept.rng"),
    ("Composite", "dita-1.3/technicalContent/rng/ditabase.rng"),
    ("General Task", "dita-1.3/technicalContent/rng/generalTask.rng"),
    ("Glossary", "dita-1.3/technicalContent/rng/glossary.rng"),
    ("Glossary Entry", "dita-1.3/technicalContent/rng/glossentry.rng"),
    ("Glossary Group", "dita-1.3/technicalContent/rng/glossgroup.rng"),
    ("Map", "dita-1.3/technicalContent/rng/map.rng"),
    ("Reference", "dita-1.3/technicalContent/rng/reference.rng"),
    ("Task", "dita-1.3/technicalContent/rng/task.rng"),
    ("Topic", "dita-1.3/technicalContent/rng/topic.rng"),
    ("Troubleshooting", "dita-1.3/technicalContent/rng/troubleshooting.rng"),
];

/// The schema whose file has this name, whichever kind of schema it's the name of: `concept.dtd`, `concept.xsd`.
fn by_file_name(address: &str) -> Option<&'static str> {
    // urn:oasis:names:tc:dita:rng:concept.rng:1.3 has it in the middle
    let stem = address.rsplit(['/', ':', '\\']).find_map(|part| {
        let (stem, extension) = part.rsplit_once('.')?;
        matches!(extension, "dtd" | "rng" | "rnc" | "xsd").then_some(stem)
    })?;
    let of = |path: &str| path.rsplit('/').next().and_then(|f| f.strip_suffix(".rng")).is_some_and(|s| s.eq_ignore_ascii_case(stem));
    DITA.iter().find(|(_, path)| of(path)).map(|(_, path)| *path)
}

/// The RELAX NG schema that a file names with `<?xml-model?>`. It can name Schematron rules in the same way.
fn model(file: &XmlFile) -> Option<String> {
    let all = file.doc.nodes.iter().filter_map(|n| match &n.kind {
        Kind::Instruction { target } if target == "xml-model" => {
            let text = &file.source.text[n.span.clone()];
            let from = text.find("href=")? + 6;
            let quote = text[..from].chars().next_back()?;
            Some(text[from..].split(quote).next()?.to_string())
        }
        _ => None,
    });
    all.into_iter().find(|a| a.contains(".rng") || a.contains(".rnc"))
}

/// Is a schema a file of the project's? Then it may differ from the standard, whatever it's called.
fn own(file: &XmlFile, loader: &Loader, address: &str) -> bool {
    let folder = paths::folder(&file.source.path);
    loader.files.is_file(&paths::normalize(&folder.join(paths::percent_decode(address))))
}

/// The schema that a DITA file follows, or what it says it follows when that isn't built in.
fn dita_schema(file: &XmlFile, loader: &Loader) -> Result<&'static str, String> {
    let root = file.doc.root().unwrap_or_default();
    let named = |address: &str| by_file_name(address).filter(|_| !own(file, loader, address)).ok_or(address.to_string());
    if let Some(doctype) = file.doc.doctype() {
        if let Some(public) = &doctype.public_id {
            let id = tidy(public);
            let kind = id.strip_prefix("-//OASIS//DTD DITA ").and_then(|k| k.split("//").next()).unwrap_or("");
            // DITA 1.3 allows all that 1.0 to 1.2 do; 2.0 is different
            let kind = match kind.split_once(' ') {
                Some((version, kind)) if version.starts_with("1.") => kind,
                _ => kind,
            };
            let known = DITA.iter().find(|(name, _)| name.eq_ignore_ascii_case(kind));
            return known.map(|(_, path)| *path).ok_or(id);
        }
        if let Some(system) = &doctype.system_id {
            return named(system);
        }
    }
    if let Some(address) = model(file) {
        return named(&address);
    }
    let element = file.doc.element(root);
    let location = element.and_then(|e| e.attributes.iter().find(|a| a.name.ends_with(":noNamespaceSchemaLocation")));
    if let Some(location) = location {
        return named(location.value.trim());
    }
    let name = element.map_or("", |e| split_name(&e.name).1);
    let name = if name == "dita" { "ditabase" } else { name };
    by_file_name(&format!("{name}.rng")).ok_or(format!("<{name}>"))
}

// --- Showing a file to a schema ---------------------------------------------------------------------------------

/// An element, and the one it's in. That can be in another file.
#[derive(Clone)]
pub struct Placed {
    pub el: El,
    outer: Option<Rc<Placed>>,
}

impl Placed {
    pub fn root(el: El) -> Self {
        Placed { el, outer: None }
    }

    fn namespace(&self, prefix: &str) -> Option<&str> {
        let own = self.el.file.doc.namespace(self.el.id, prefix);
        // an entity's text is read as if it stood where it's used
        own.or_else(|| self.outer.as_ref().filter(|_| self.el.file.fragment)?.namespace(prefix))
    }

    fn name(&self) -> Name {
        let (prefix, local) = split_name(self.el.file.doc.nodes[self.el.id].name());
        Name::new(self.namespace(prefix).unwrap_or(""), local)
    }

    /// The attributes, with their names as written. None for the ones that aren't for the schema: they declare a
    /// namespace, or say which schema it is.
    fn attributes(&self) -> impl Iterator<Item = (&xml::Attribute, Option<Name>)> {
        let all = self.el.file.doc.element(self.el.id).map_or(&[][..], |e| &e.attributes);
        all.iter().map(|a| {
            let name = match split_name(&a.name) {
                ("", "xmlns") | ("xmlns", _) => None,
                ("", local) => Some(Name::new("", local)),
                ("xml", local) => Some(Name::new(XML, local)),
                (prefix, local) => match self.namespace(prefix) {
                    Some(XSI) => None,
                    namespace => Some(Name::new(namespace.unwrap_or(""), local)),
                },
            };
            (a, name)
        })
    }

    /// The nearest element around it, or itself, that has a place in a file. The text of an entity doesn't.
    fn in_a_file(&self) -> &Placed {
        match &self.outer {
            Some(outer) if self.el.file.entity_text => outer.in_a_file(),
            _ => self,
        }
    }
}

/// A document with its entities and included files in place.
struct Whole<'a, 'f>(&'a mut Loader<'f>);

impl Tree for Whole<'_, '_> {
    type Element = Placed;

    fn name(&self, element: &Placed) -> Name {
        element.name()
    }

    fn same(&self, a: &Placed, b: &Placed) -> bool {
        a.el.key() == b.el.key()
    }

    fn attributes(&self, element: &Placed) -> Vec<(Name, String)> {
        let value = |a: &xml::Attribute| element.el.attr(&a.name).unwrap_or_default();
        element.attributes().filter_map(|(a, name)| Some((name?, value(a)))).collect()
    }

    fn content(&mut self, element: &Placed) -> Content<Placed> {
        let gaps = self.0.gaps;
        let content = self.0.content(&element.el);
        let outer = Some(Rc::new(element.clone()));
        let items = content.into_iter().map(|c| match c {
            xmlfile::Content::El(el) => Item::Element(Placed { el, outer: outer.clone() }),
            xmlfile::Content::Text(text) => Item::Text(text),
        });
        Content { items: items.collect(), whole: self.0.gaps == gaps }
    }
}

/// What's said about an element that Frames has no way to show.
pub fn unknown_element(name: &str) -> String {
    format!("Frames doesn't know <{name}>, so its text is shown without any style")
}

fn report(loader: &mut Loader, findings: Vec<Finding<Placed>>) {
    for Finding { element, attribute, unknown, message } in findings {
        if unknown {
            // it isn't Frames that falls short here
            let said = unknown_element(element.el.name());
            loader.problems.retain(|p| p.message != said);
        }
        let there = element.in_a_file();
        let place = there.attributes().find(|(_, name)| *name == attribute && attribute.is_some()).map(|(a, _)| {
            let text = &there.el.file.source.text[..a.value_span.start];
            text.rfind(a.name.as_str()).unwrap_or(there.el.at())
        });
        match place.filter(|_| there.el.key() == element.el.key()) {
            Some(at) => loader.report_at(&there.el.file.source.clone(), at, Severity::Error, message),
            None => loader.report(&there.el.clone(), Severity::Error, message),
        }
    }
}

/// Checks every DITA file that was read. A file that isn't well-formed waits until that's put right.
pub fn check_dita(loader: &mut Loader) {
    loader.begin_again();
    for file in loader.all() {
        if file.fragment || !file.doc.errors.is_empty() {
            continue;
        }
        let Some(root) = loader.root(&file.source.path) else { continue };
        match dita_schema(&file, loader) {
            Ok(path) => {
                let findings = schema(path).borrow_mut().check(&mut Whole(loader), &Placed::root(root));
                report(loader, findings);
            }
            Err(what) => {
                let message = format!("{what} isn't one of DITA 1.3's document types, so its files aren't checked against a schema");
                loader.report(&root, Severity::NotYet, message);
            }
        }
    }
}

/// Checks one file against a schema of your choice, without DocBook's rules.
pub fn check_file(path: &Path, schema_path: &'static str, files: &Files) -> Vec<Problem> {
    let mut loader = Loader::new(files);
    if let Some(root) = loader.root(path).filter(|r| r.file.doc.errors.is_empty()) {
        let findings = schema(schema_path).borrow_mut().check(&mut Whole(&mut loader), &Placed::root(root));
        report(&mut loader, findings);
    }
    loader.problems
}

/// Checks a DocBook document, from its root to the last file it includes.
pub fn check_docbook(loader: &mut Loader, root: &El) {
    if loader.all().iter().any(|f| !f.doc.errors.is_empty()) {
        return;
    }
    let path = match docbook_schema(&root.file, loader) {
        Ok(path) => path,
        Err(message) => return loader.report(root, Severity::NotYet, message),
    };
    let top = Placed::root(root.clone());
    loader.begin_again();
    let findings = schema(path).borrow_mut().check(&mut Whole(loader), &top);
    report(loader, findings);
    loader.begin_again();
    let mut rules = Rules { all: rules(path), ids: HashMap::new(), links: vec![] };
    rules.walk(loader, &top, &mut vec![]);
    rules.finish(loader);
}

/// The schema that a DocBook file follows, or why it isn't checked.
pub fn docbook_schema(file: &XmlFile, loader: &Loader) -> Result<&'static str, String> {
    let root = file.doc.root().unwrap_or_default();
    let prefix = split_name(file.doc.nodes[root].name()).0;
    if file.doc.namespace(root, prefix) != Some(DOCBOOK) {
        return Err("DocBook 4 isn't checked against its schema, only DocBook 5".into());
    }
    if let Some(address) = model(file)
        && (own(file, loader, &address) || !address.rsplit(['/', ':']).any(|part| part.starts_with("docbook")))
    {
        return Err(format!("This document has a schema of its own, {address}, so it isn't checked against DocBook's"));
    }
    match file.doc.attribute(root, "version").map(|a| a.value.trim()) {
        Some("5.0") => Ok("docbook/docbook-5.0.rng"),
        Some("5.1") => Ok("docbook/docbook-5.1.rng"),
        Some("5.2") | None => Ok("docbook/docbook-5.2.rng"),
        Some(other) => Err(format!("DocBook {other} isn't one of the versions Frames has a schema for: 5.0, 5.1 and 5.2")),
    }
}

/// The path of the schema that a file is checked against, if there is one.
pub fn schema_of(path: &Path, files: &Files) -> Option<&'static str> {
    let mut loader = Loader::new(files);
    let file = loader.root(path)?.file;
    match xmlfile::vocabulary(path, &file.source.text)? {
        Vocabulary::DocBook => docbook_schema(&file, &loader).ok(),
        Vocabulary::DitaMap | Vocabulary::DitaTopic => dita_schema(&file, &loader).ok(),
    }
}

/// What can be written at a place in a file.
#[derive(Debug, Clone, PartialEq)]
pub enum Allowed {
    /// Inside an element.
    Content { elements: Vec<Choice>, text: bool },
    /// Inside a start tag: the attributes it doesn't have yet.
    Attributes(Vec<AttributeChoice>),
}

/// What the schema allows at a place in a file, for completion. None when there's no schema for the file, or the place
/// isn't in an element. A file that's half typed has an answer too, as far as it can be followed.
pub fn allowed_at(path: &Path, place: usize, files: &Files) -> Option<Allowed> {
    let schema = schema(schema_of(path, files)?);
    let mut loader = Loader::new(files);
    let root = loader.root(path)?;
    let doc = root.file.doc.clone();
    let mut chain = vec![Placed::root(root.clone())];
    let in_tag = |id: NodeId| doc.element(id).is_some_and(|e| {
        // a tag whose end is missing goes on for as long as it's being typed
        let end = e.start_tag.end + usize::from(!root.file.source.text[e.start_tag.clone()].ends_with('>'));
        e.start_tag.start < place && place < end
    });
    let has = |id: NodeId| {
        let whole = &doc.nodes[id].span;
        // just after its last character is outside it, unless its end tag is still missing
        let open = doc.element(id).is_some_and(|e| e.end_tag.is_none() && !root.file.source.text[e.start_tag.clone()].ends_with("/>"));
        whole.start < place && (place < whole.end || open && place == whole.end)
    };
    let mut at = root.id;
    if !has(at) {
        return None;
    }
    while let Some(&inner) = doc.nodes[at].children.iter().find(|&&c| doc.element(c).is_some() && has(c)) {
        at = inner;
        chain.push(Placed { el: root.with(at), outer: chain.last().cloned().map(Rc::new) });
    }
    let last = chain.last()?.el.clone();
    let mut schema = schema.borrow_mut();
    if in_tag(at) {
        return Some(Allowed::Attributes(schema.attribute_choices(&mut Whole(&mut loader), &chain)));
    }
    let before = loader.elements_before(&last, place);
    let (elements, text) = schema.choices(&mut Whole(&mut loader), &chain, before);
    Some(Allowed::Content { elements, text })
}

// --- DocBook's rules --------------------------------------------------------------------------------------------

/// A rule that DocBook's schema has besides its RELAX NG, written in Schematron.
#[derive(Debug, Clone, PartialEq)]
enum Rule {
    /// The outermost element needs a version.
    Version,
    /// The first can't have the second in it, however deep.
    Without(String, String),
    /// On this element, this attribute has to lead to that element.
    LeadsTo(String, String, String),
    /// One that Frames doesn't follow yet: where it counts, and what it says.
    Unknown { name: String, attribute: Option<(String, Option<String>)>, says: String },
}

/// The Schematron rules in a DocBook schema. There are hundreds, but of only a few shapes.
fn rules(path: &'static str) -> Rc<Vec<Rule>> {
    thread_local!(static READ: RefCell<HashMap<&'static str, Rc<Vec<Rule>>>> = RefCell::default());
    READ.with_borrow_mut(|read| read.entry(path).or_insert_with(|| Rc::new(read_rules(file(path).unwrap_or("")))).clone())
}

fn read_rules(text: &str) -> Vec<Rule> {
    let doc = xml::parse(text);
    let mut rules: Vec<Rule> = vec![];
    for id in 0..doc.nodes.len() {
        let (prefix, name) = split_name(doc.nodes[id].name());
        let schematron = |ns: Option<&str>| ns.is_some_and(|ns| ns.contains("schematron"));
        if name != "assert" || !schematron(doc.namespace(id, prefix)) {
            continue;
        }
        let value = |id: NodeId, name: &str| doc.attribute(id, name).map_or(String::new(), |a| tidy(&a.value));
        let (context, test) = (value(doc.nodes[id].parent, "context"), value(id, "test"));
        let says = doc.nodes[id].children.iter().filter_map(|&c| match &doc.nodes[c].kind {
            Kind::Text(t) => Some(t.as_str()),
            _ => None,
        }).collect::<String>();
        let rule = rule(&context, &test, &tidy(&says));
        if !rules.contains(&rule) {
            rules.push(rule);
        }
    }
    rules
}

fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn rule(context: &str, test: &str, says: &str) -> Rule {
    if context.starts_with('/') && test == "@version" {
        return Rule::Version;
    }
    let (name, condition) = context.split_once('[').map_or((context, None), |(n, c)| (n, Some(c.trim_end_matches(']'))));
    let name = split_name(name).1.to_string();
    let attribute = condition.and_then(|c| c.strip_prefix('@')).map(|c| match c.split_once('=') {
        Some((a, value)) => (a.to_string(), Some(value.trim_matches('\'').to_string())),
        None => (c.to_string(), None),
    });
    if let Some(inner) = test.strip_prefix("not(.//db:").and_then(|t| t.strip_suffix(')')) {
        return Rule::Without(name, inner.to_string());
    }
    let leads = test.strip_prefix("local-name(//*[@xml:id=current()/@").and_then(|t| {
        let (attribute, rest) = t.split_once("]) = '")?;
        let (target, rest) = rest.split_once('\'')?;
        rest.starts_with(" and namespace-uri(").then(|| Rule::LeadsTo(name.clone(), attribute.into(), target.into()))
    });
    leads.unwrap_or(Rule::Unknown { name, attribute, says: says.into() })
}

/// The rules at work in one document.
struct Rules {
    all: Rc<Vec<Rule>>,
    /// The name of the element with each id.
    ids: HashMap<String, String>,
    /// Links that have to lead to one element: where, the attribute, the id and what it should be.
    links: Vec<(Placed, String, String, String)>,
}

impl Rules {
    fn walk(&mut self, loader: &mut Loader, at: &Placed, around: &mut Vec<String>) {
        let name = at.el.name().to_string();
        if *at.name().namespace == *DOCBOOK {
            self.element(loader, at, &name, around);
        }
        around.push(name);
        for item in Whole(loader).content(at).items {
            if let Item::Element(child) = item {
                self.walk(loader, &child, around);
            }
        }
        around.pop();
    }

    fn element(&mut self, loader: &mut Loader, at: &Placed, name: &str, around: &[String]) {
        if let Some(id) = at.el.filled("xml:id") {
            self.ids.entry(id).or_insert(name.into());
        }
        let there = at.in_a_file().el.clone();
        let mut inside = HashSet::new();
        for rule in self.all.clone().iter() {
            match rule {
                Rule::Version => {
                    if around.is_empty() && at.el.attr("version").is_none() {
                        let message = format!("<{name}> needs the attribute version, because it's the outermost element");
                        loader.report(&there, Severity::Error, message);
                    }
                }
                Rule::Without(outer, inner) => {
                    if inner == name && around.contains(outer) && inside.insert(outer) {
                        loader.report(&there, Severity::Error, format!("<{name}> isn't allowed anywhere inside <{outer}>"));
                    }
                }
                Rule::LeadsTo(on, attribute, target) => {
                    if let Some(id) = at.el.filled(attribute).filter(|_| on == name) {
                        self.links.push((at.clone(), attribute.clone(), id, target.clone()));
                    }
                }
                Rule::Unknown { name: on, attribute, says } => {
                    let counts = attribute.as_ref().is_none_or(|(a, value)| {
                        at.el.attr(a).is_some_and(|v| value.as_ref().is_none_or(|wanted| *wanted == v))
                    });
                    if (on == name || on == "*") && counts {
                        loader.report(&there, Severity::NotYet, format!("This rule of DocBook isn't checked: {says}"));
                    }
                }
            }
        }
    }

    fn finish(self, loader: &mut Loader) {
        for (at, attribute, id, target) in self.links {
            // an id that isn't there is reported with the other links
            if let Some(found) = self.ids.get(&id).filter(|name| **name != target) {
                let there = at.in_a_file().el.clone();
                let message = format!("{attribute} on <{}> has to lead to a <{target}>, and {id} is a <{found}>", at.el.name());
                loader.report(&there, Severity::Error, message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_schema_can_be_read() {
        for (path, _) in FILES.iter().filter(|(p, _)| p.starts_with("docbook/") || DITA.iter().any(|(_, d)| d == p)) {
            Schema::read(path, &|p| file(p).map(String::from)).unwrap_or_else(|e| panic!("{path}: {e}"));
        }
        assert!(DITA.iter().all(|(_, path)| file(path).is_some()));
    }

    #[test]
    fn the_public_ids_are_the_schemas_own() {
        // each DITA schema says which public id its DTD has
        let shells: Vec<_> = FILES.iter().filter(|(_, text)| text.contains("<dtdShell>")).collect();
        assert_eq!(shells.len(), DITA.len());
        for (path, text) in shells {
            let line = text.split("<dtdShell>").nth(1).and_then(|t| t.split("</dtdShell>").next()).unwrap_or("");
            let kind = line.split("/>").nth(1).and_then(|k| k.split("//").next()).unwrap_or("").trim();
            assert!(DITA.contains(&(kind, path)), "{path} is {kind}");
        }
    }

    #[test]
    fn schema_files_are_known_by_name() {
        let concept = Some("dita-1.3/technicalContent/rng/concept.rng");
        for name in ["concept.dtd", "urn:oasis:names:tc:dita:xsd:concept.xsd:1.3", "http://docs.oasis-open.org/dita/dtd/concept.dtd"] {
            assert_eq!(by_file_name(name), concept, "{name}");
        }
        assert_eq!(by_file_name("GENERALTASK.dtd"), Some("dita-1.3/technicalContent/rng/generalTask.rng"));
        assert_eq!(by_file_name("ourConcept.dtd"), None);
    }

    #[test]
    fn docbooks_rules_are_understood() {
        let without = |a: &str, b: &str| Rule::Without(a.into(), b.into());
        for path in ["docbook/docbook-5.0.rng", "docbook/docbook-5.1.rng", "docbook/docbook-5.2.rng"] {
            let rules = rules(path);
            assert!(rules.contains(&Rule::Version) && rules.contains(&without("footnote", "table")), "{path}");
            assert!(rules.contains(&Rule::LeadsTo("firstterm".into(), "linkend".into(), "glossentry".into())), "{path}");
            let unknown = rules.iter().filter(|r| matches!(r, Rule::Unknown { .. })).count();
            assert!(unknown <= 10, "{path}: {unknown}");
        }
    }
}

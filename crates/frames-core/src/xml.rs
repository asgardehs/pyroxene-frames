//! An XML parser that loses nothing.
//!
//! Most XML parsers give a program the *meaning* of a file and drop how it was written: the order of attributes,
//! which quotes they had, entity references, CDATA, the space inside tags. Writing the file out again then changes
//! lines nobody touched. This one keeps the place of every part instead, so an edit can replace exactly the bytes
//! it is about, and the rest of the file stays as its author left it.
//!
//! It also gives a tree for a file with mistakes in it. An editor has to: half-typed is the usual state of a file
//! being written. The mistakes are in [`Document::errors`]; a file is well-formed when there are none.

use std::ops::Range;

pub type NodeId = usize;

/// The document itself: a node above the root element, for the comments and declarations beside it.
pub const TOP: NodeId = 0;

#[derive(Debug, Clone, PartialEq)]
pub struct Mistake {
    pub at: usize,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct Node {
    pub parent: NodeId,
    /// Everything the node is written as. For an element, from its start tag to its end tag.
    pub span: Range<usize>,
    pub kind: Kind,
    pub children: Vec<NodeId>,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Top,
    Element(Element),
    /// Text, with its character references and the five built-in entities worked out.
    Text(String),
    CData(String),
    Comment,
    /// `<?target ...?>`, which includes the XML declaration.
    Instruction { target: String },
    /// `&name;`, for an entity the DTD declares.
    Entity(String),
    Doctype(Doctype),
    /// Something that isn't XML, such as an end tag with no start.
    Stray,
}

#[derive(Debug, Clone)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<Attribute>,
    pub start_tag: Range<usize>,
    /// None for `<a/>`, and for an element whose end is missing.
    pub end_tag: Option<Range<usize>>,
}

#[derive(Debug, Clone)]
pub struct Attribute {
    pub name: String,
    /// With character references worked out. An entity the DTD declares is left as `&name;`.
    pub value: String,
    /// Where the value is written, without its quotes.
    pub value_span: Range<usize>,
    pub quote: char,
}

#[derive(Debug, Clone, Default)]
pub struct Doctype {
    pub name: String,
    pub public_id: Option<String>,
    pub system_id: Option<String>,
    /// What is between `[` and `]`.
    pub subset: Option<Range<usize>>,
}

#[derive(Debug, Clone)]
pub struct Document {
    pub nodes: Vec<Node>,
    pub errors: Vec<Mistake>,
}

impl Document {
    pub fn root(&self) -> Option<NodeId> {
        self.nodes[TOP].children.iter().copied().find(|&id| self.element(id).is_some())
    }

    pub fn element(&self, id: NodeId) -> Option<&Element> {
        match &self.nodes[id].kind {
            Kind::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn attribute(&self, id: NodeId, name: &str) -> Option<&Attribute> {
        self.element(id)?.attributes.iter().find(|a| a.name == name)
    }

    pub fn doctype(&self) -> Option<&Doctype> {
        self.nodes[TOP].children.iter().find_map(|&id| match &self.nodes[id].kind {
            Kind::Doctype(d) => Some(d),
            _ => None,
        })
    }

    /// The namespace a prefix stands for at a node; "" is the default namespace.
    pub fn namespace(&self, mut id: NodeId, prefix: &str) -> Option<&str> {
        if prefix == "xml" {
            return Some("http://www.w3.org/XML/1998/namespace");
        }
        loop {
            if let Some(e) = self.element(id) {
                let found = e.attributes.iter().find(|a| match a.name.strip_prefix("xmlns") {
                    Some("") => prefix.is_empty(),
                    Some(rest) => rest.strip_prefix(':') == Some(prefix) && !prefix.is_empty(),
                    None => false,
                });
                if let Some(a) = found {
                    return (!a.value.is_empty()).then_some(a.value.as_str());
                }
            }
            if id == TOP {
                return None;
            }
            id = self.nodes[id].parent;
        }
    }
}

/// A name's prefix ("" without one) and the part after it.
pub fn split_name(name: &str) -> (&str, &str) {
    name.split_once(':').unwrap_or(("", name))
}

/// Reads a whole XML file.
pub fn parse(text: &str) -> Document {
    Parser::new(text, false).run()
}

/// Reads a piece of a document, such as what an entity stands for: any number of elements, and text beside them.
pub fn parse_fragment(text: &str) -> Document {
    Parser::new(text, true).run()
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    fragment: bool,
    nodes: Vec<Node>,
    open: Vec<NodeId>,
    errors: Vec<Mistake>,
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn is_name_start(c: char) -> bool {
    matches!(c, ':' | '_' | 'A'..='Z' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}'
        | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}'
        | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}' | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}'
        | '\u{10000}'..='\u{EFFFF}')
}

fn is_name_char(c: char) -> bool {
    is_name_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

/// The characters XML 1.0 allows in a file.
fn is_allowed(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

/// The name a text starts with, or "".
pub fn leading_name(text: &str) -> &str {
    if !text.starts_with(is_name_start) {
        return "";
    }
    &text[..text.find(|c| !is_name_char(c)).unwrap_or(text.len())]
}

impl<'a> Parser<'a> {
    fn new(text: &'a str, fragment: bool) -> Self {
        let top = Node { parent: TOP, span: 0..text.len(), kind: Kind::Top, children: vec![] };
        Parser { text, at: 0, fragment, nodes: vec![top], open: vec![TOP], errors: vec![] }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn mistake(&mut self, at: usize, message: impl Into<String>) {
        self.errors.push(Mistake { at, message: message.into() });
    }

    fn add(&mut self, span: Range<usize>, kind: Kind) -> NodeId {
        let parent = *self.open.last().unwrap();
        let id = self.nodes.len();
        self.nodes.push(Node { parent, span, kind, children: vec![] });
        self.nodes[parent].children.push(id);
        id
    }

    fn run(mut self) -> Document {
        if let Some((i, c)) = self.text.char_indices().find(|&(_, c)| !is_allowed(c)) {
            self.mistake(i, format!("The character U+{:04X} isn't allowed in XML", c as u32));
        }
        while self.at < self.text.len() {
            let rest = self.rest();
            if rest.starts_with("<!--") {
                self.comment();
            } else if rest.starts_with("<![CDATA[") {
                self.cdata();
            } else if rest.starts_with("<!DOCTYPE") {
                self.doctype();
            } else if rest.starts_with("<?") {
                self.instruction();
            } else if rest.starts_with("</") {
                self.end_tag();
            } else if rest.starts_with('<') && rest[1..].starts_with(is_name_start) {
                self.start_tag();
            } else if rest.starts_with('<') {
                self.mistake(self.at, "A < in text has to be written &lt;");
                self.add(self.at..self.at + 1, Kind::Text("<".into()));
                self.at += 1;
            } else {
                self.text();
            }
        }
        while self.open.len() > 1 {
            let id = self.open.pop().unwrap();
            let at = self.nodes[id].span.start;
            self.nodes[id].span.end = self.text.len();
            let name = self.nodes[id].name().to_string();
            self.mistake(at, format!("<{name}> is never closed"));
        }
        if !self.fragment {
            self.check_top();
        }
        self.errors.sort_by_key(|e| e.at);
        Document { nodes: self.nodes, errors: self.errors }
    }

    /// One root element, and nothing but comments and the like beside it.
    fn check_top(&mut self) {
        let mut roots = 0;
        for id in self.nodes[TOP].children.clone() {
            let at = self.nodes[id].span.start;
            let message = match &self.nodes[id].kind {
                Kind::Element(_) => {
                    roots += 1;
                    (roots == 2).then_some("There can be only one root element")
                }
                Kind::Text(t) if !t.chars().all(is_space) => Some("Text outside the root element"),
                Kind::CData(_) | Kind::Entity(_) => Some("Text outside the root element"),
                Kind::Doctype(_) if roots > 0 => Some("The DOCTYPE has to come before the root element"),
                _ => None,
            };
            if let Some(m) = message {
                self.mistake(at, m);
            }
        }
        if roots == 0 {
            self.mistake(0, "There's no root element");
        }
    }

    /// Where `end` is, counted from `from` in the rest of the text; the end of the file when it's missing.
    fn until(&mut self, from: usize, end: &str, what: &str) -> (usize, usize) {
        match self.rest()[from..].find(end) {
            Some(i) => (self.at + from + i, self.at + from + i + end.len()),
            None => {
                self.mistake(self.at, format!("{what} is never closed with {end}"));
                (self.text.len(), self.text.len())
            }
        }
    }

    fn comment(&mut self) {
        let (inner, end) = self.until(4, "-->", "This comment");
        let body = &self.text[self.at + 4..inner];
        if let Some(i) = body.find("--") {
            self.mistake(self.at + 4 + i, "-- isn't allowed inside a comment");
        } else if body.ends_with('-') {
            self.mistake(inner - 1, "A comment can't end in --->");
        }
        self.add(self.at..end, Kind::Comment);
        self.at = end;
    }

    fn cdata(&mut self) {
        let (inner, end) = self.until(9, "]]>", "This CDATA section");
        let body = line_ends(&self.text[self.at + 9..inner]);
        self.add(self.at..end, Kind::CData(body));
        self.at = end;
    }

    fn instruction(&mut self) {
        let (_, end) = self.until(2, "?>", "This processing instruction");
        let target = leading_name(&self.rest()[2..]).to_string();
        if target.is_empty() {
            self.mistake(self.at, "A processing instruction needs a name right after <?");
        } else if target.eq_ignore_ascii_case("xml") && (self.at > 0 && !self.fragment) {
            self.mistake(self.at, "The XML declaration has to be the very first thing in the file");
        }
        self.add(self.at..end, Kind::Instruction { target });
        self.at = end;
    }

    fn doctype(&mut self) {
        let start = self.at;
        let mut d = Doctype::default();
        let mut i = start + "<!DOCTYPE".len();
        let mut words = 0;
        loop {
            let rest = &self.text[i..];
            let Some(c) = rest.chars().next() else {
                self.mistake(start, "This DOCTYPE is never closed with >");
                break;
            };
            match c {
                '>' => {
                    i += 1;
                    break;
                }
                '[' => {
                    let end = i + 1 + subset_length(&rest[1..]);
                    d.subset = Some(i + 1..end);
                    i = (end + 1).min(self.text.len());
                }
                '"' | '\'' => {
                    let end = rest[1..].find(c).map_or(self.text.len(), |n| i + 1 + n);
                    let id = self.text[i + 1..end].to_string();
                    if words == 2 && d.public_id.is_none() && d.system_id.is_none() && self.text[start..i].contains("PUBLIC") {
                        d.public_id = Some(id);
                    } else {
                        d.system_id = Some(id);
                    }
                    i = (end + 1).min(self.text.len());
                }
                c if is_space(c) => i += 1,
                _ => {
                    let word = leading_name(rest);
                    if words == 0 {
                        d.name = word.to_string();
                    }
                    words += 1;
                    i += word.len().max(c.len_utf8());
                }
            }
        }
        self.add(start..i, Kind::Doctype(d));
        self.at = i;
    }

    fn end_tag(&mut self) {
        let start = self.at;
        let name = leading_name(&self.rest()[2..]).to_string();
        let after = start + 2 + name.len();
        let space = self.text[after..].len() - self.text[after..].trim_start_matches(is_space).len();
        let mut end = after + space;
        if self.text[end..].starts_with('>') {
            end += 1;
        } else {
            self.mistake(start, format!("The end tag </{name} is missing its >"));
        }
        self.at = end;
        let found = self.open.iter().rposition(|&id| id != TOP && self.nodes[id].name() == name);
        let Some(depth) = found else {
            self.mistake(start, format!("</{name}> closes nothing: there's no <{name}> open here"));
            self.add(start..end, Kind::Stray);
            return;
        };
        while self.open.len() > depth + 1 {
            let id = self.open.pop().unwrap();
            self.nodes[id].span.end = start;
            let (at, inner) = (self.nodes[id].span.start, self.nodes[id].name().to_string());
            self.mistake(at, format!("<{inner}> isn't closed before </{name}>"));
        }
        let id = self.open.pop().unwrap();
        self.nodes[id].span.end = end;
        if let Kind::Element(e) = &mut self.nodes[id].kind {
            e.end_tag = Some(start..end);
        }
    }

    fn start_tag(&mut self) {
        let start = self.at;
        let name = leading_name(&self.rest()[1..]).to_string();
        let mut i = start + 1 + name.len();
        let mut attributes: Vec<Attribute> = vec![];
        let mut empty = false;
        loop {
            let rest = &self.text[i..];
            let trimmed = rest.trim_start_matches(is_space);
            let spaced = trimmed.len() < rest.len();
            i += rest.len() - trimmed.len();
            if trimmed.starts_with("/>") {
                i += 2;
                empty = true;
                break;
            }
            if trimmed.starts_with('>') {
                i += 1;
                break;
            }
            if trimmed.is_empty() || trimmed.starts_with('<') {
                self.mistake(start, format!("The tag <{name} is missing its >"));
                break;
            }
            let attribute = leading_name(trimmed);
            if attribute.is_empty() {
                let c = trimmed.chars().next().unwrap();
                self.mistake(i, format!("{c} doesn't belong in the tag <{name}>"));
                i += c.len_utf8();
                continue;
            }
            if !spaced {
                self.mistake(i, format!("There has to be a space before {attribute}"));
            }
            let at = i;
            i += attribute.len();
            i += self.text[i..].len() - self.text[i..].trim_start_matches(is_space).len();
            if !self.text[i..].starts_with('=') {
                self.mistake(at, format!("The attribute {attribute} has no value"));
                continue;
            }
            i += 1;
            i += self.text[i..].len() - self.text[i..].trim_start_matches(is_space).len();
            let Some(quote) = self.text[i..].chars().next().filter(|c| matches!(c, '"' | '\'')) else {
                self.mistake(at, format!("The value of {attribute} has to be in quotes"));
                continue;
            };
            i += 1;
            let Some(length) = self.text[i..].find(quote) else {
                self.mistake(at, format!("The value of {attribute} is missing its closing {quote}"));
                continue;
            };
            let span = i..i + length;
            i += length + 1;
            let raw = &self.text[span.clone()];
            if let Some(n) = raw.find('<') {
                self.mistake(span.start + n, format!("A < in the value of {attribute} has to be written &lt;"));
            }
            if attributes.iter().any(|a| a.name == attribute) {
                self.mistake(at, format!("<{name}> has the attribute {attribute} twice"));
            }
            let value = self.references(raw, span.start, true);
            attributes.push(Attribute { name: attribute.to_string(), value, value_span: span, quote });
        }
        let element = Element { name, attributes, start_tag: start..i, end_tag: None };
        let id = self.add(start..i, Kind::Element(element));
        self.at = i;
        self.check_prefixes(id);
        if !empty {
            self.open.push(id);
        }
    }

    fn check_prefixes(&mut self, id: NodeId) {
        let document = Document { nodes: std::mem::take(&mut self.nodes), errors: vec![] };
        let e = document.element(id).unwrap();
        let names = std::iter::once(&e.name).chain(e.attributes.iter().map(|a| &a.name));
        let mut unknown: Vec<&str> = names
            .map(|n| split_name(n).0)
            .filter(|p| !p.is_empty() && *p != "xmlns" && document.namespace(id, p).is_none())
            .collect();
        unknown.dedup();
        let at = document.nodes[id].span.start;
        // A fragment may use a prefix from the document it goes into.
        if !self.fragment {
            for p in unknown {
                self.errors.push(Mistake { at, message: format!("The prefix {p}: has no xmlns:{p} to say what it means") });
            }
        }
        self.nodes = document.nodes;
    }

    /// Text up to the next tag, with a node of its own for each entity the DTD would have to explain.
    fn text(&mut self) {
        let end = self.rest().find('<').map_or(self.text.len(), |n| self.at + n);
        if let Some(n) = self.text[self.at..end].find("]]>") {
            self.mistake(self.at + n, "]]> in text has to be written ]]&gt;");
        }
        while self.at < end {
            let run = &self.text[self.at..end];
            let entity = declared_entities(run).next();
            let stop = entity.as_ref().map_or(end, |(span, _)| self.at + span.start);
            if stop > self.at {
                let value = self.references(&self.text[self.at..stop], self.at, false);
                self.add(self.at..stop, Kind::Text(value));
            }
            self.at = stop;
            if let Some((span, name)) = entity {
                let after = stop + span.len();
                self.add(stop..after, Kind::Entity(name.to_string()));
                self.at = after;
            }
        }
    }

    /// Works out character references and the five built-in entities, and reports an `&` that is neither.
    fn references(&mut self, raw: &str, start: usize, attribute: bool) -> String {
        let (value, bad) = unescape(raw, attribute);
        for (at, message) in bad {
            self.mistake(start + at, message);
        }
        value
    }
}

impl Node {
    pub fn name(&self) -> &str {
        match &self.kind {
            Kind::Element(e) => &e.name,
            _ => "",
        }
    }
}

/// How far the `]` that ends an internal subset is, past quotes and comments that may hold one.
fn subset_length(text: &str) -> usize {
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let rest = &text[i..];
        let skip = |open: usize, end: &str| rest[open..].find(end).map_or(rest.len(), |n| open + n + end.len());
        i += match c {
            ']' => return i,
            '"' => skip(1, "\""),
            '\'' => skip(1, "'"),
            '<' if rest.starts_with("<!--") => skip(4, "-->"),
            '<' if rest.starts_with("<?") => skip(2, "?>"),
            '<' if rest.starts_with("<![") => skip(3, "]]>"),
            _ => c.len_utf8(),
        };
    }
    text.len()
}

const BUILT_IN: [(&str, char); 5] = [("lt", '<'), ("gt", '>'), ("amp", '&'), ("quot", '"'), ("apos", '\'')];

/// The `&name;` references in a text that only a DTD can explain, with where each is.
pub fn declared_entities(text: &str) -> impl Iterator<Item = (Range<usize>, &str)> {
    text.match_indices('&').filter_map(|(i, _)| {
        let name = leading_name(&text[i + 1..]);
        let end = i + 1 + name.len();
        let ours = BUILT_IN.iter().any(|(n, _)| *n == name);
        (!name.is_empty() && !ours && text[end..].starts_with(';')).then_some((i..end + 1, name))
    })
}

/// Line ends as XML gives them to a program: always `\n`.
fn line_ends(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// What a piece of text or an attribute's value means, and the mistakes in it.
pub fn unescape(raw: &str, attribute: bool) -> (String, Vec<(usize, String)>) {
    let plain = |s: &str| {
        let s = line_ends(s);
        if attribute { s.replace(['\n', '\t'], " ") } else { s }
    };
    let (mut out, mut bad) = (String::with_capacity(raw.len()), vec![]);
    let mut i = 0;
    while let Some(n) = raw[i..].find('&') {
        out.push_str(&plain(&raw[i..i + n]));
        let at = i + n;
        let rest = &raw[at + 1..];
        let name = rest.split_once(';').map_or("", |(name, _)| name);
        let known = if let Some(number) = name.strip_prefix('#') {
            let code = match number.strip_prefix('x') {
                Some(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => u32::from_str_radix(hex, 16).ok(),
                None if number.bytes().all(|b| b.is_ascii_digit()) => number.parse().ok(),
                _ => None,
            };
            code.and_then(char::from_u32).filter(|&c| is_allowed(c))
        } else {
            BUILT_IN.iter().find(|(n, _)| *n == name).map(|&(_, c)| c)
        };
        if let Some(c) = known {
            out.push(c);
            i = at + 1 + name.len() + 1;
        } else {
            let declared = !name.is_empty() && leading_name(name) == name;
            if !declared {
                let message = if rest.starts_with('#') {
                    "This isn't a character XML allows"
                } else {
                    "An & in text has to be written &amp;"
                };
                bad.push((at, message.to_string()));
            }
            out.push('&');
            i = at + 1;
        }
    }
    out.push_str(&plain(&raw[i..]));
    (out, bad)
}

/// Writes a value so it can stand between the given quotes.
pub fn escape_attribute(value: &str, quote: char) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' if quote == '"' => out.push_str("&quot;"),
            '\'' if quote == '\'' => out.push_str("&apos;"),
            '\n' | '\r' | '\t' => out.push_str(&format!("&#{};", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Puts a file together again from its pieces. It has to come out the same, whatever was in it.
    fn rebuild(text: &str, doc: &Document, id: NodeId, out: &mut String) {
        let node = &doc.nodes[id];
        match &node.kind {
            Kind::Top => node.children.iter().for_each(|&c| rebuild(text, doc, c, out)),
            Kind::Element(e) => {
                out.push_str(&text[e.start_tag.clone()]);
                node.children.iter().for_each(|&c| rebuild(text, doc, c, out));
                if let Some(end) = &e.end_tag {
                    out.push_str(&text[end.clone()]);
                }
            }
            _ => out.push_str(&text[node.span.clone()]),
        }
    }

    fn same(text: &str) -> Document {
        let doc = parse(text);
        let mut out = String::new();
        rebuild(text, &doc, TOP, &mut out);
        assert_eq!(out, text);
        doc
    }

    #[test]
    fn nothing_is_lost() {
        let text = "\u{FEFF}".trim_start_matches('\u{FEFF}').to_string()
            + "<?xml version='1.0'?>\r\n<!DOCTYPE topic PUBLIC \"-//OASIS//DTD DITA Topic//EN\" 'topic.dtd' [\n\
               <!ENTITY p \"a ] > b\"> <!-- ] -->\n]>\r\n<!-- c --><topic  id = 'a'\n x=\"&#65;&p;\" >\r\n\
               a &amp; &p; <![CDATA[ <b> ]]><b/><i  ></i ><?pi x?>é</topic >\n<!-- end -->\n";
        let doc = same(&text);
        assert_eq!(doc.errors, []);
        let d = doc.doctype().unwrap();
        assert_eq!(d.public_id.as_deref(), Some("-//OASIS//DTD DITA Topic//EN"));
        assert_eq!(d.system_id.as_deref(), Some("topic.dtd"));
        assert!(text[d.subset.clone().unwrap()].contains("ENTITY"));
        let root = doc.root().unwrap();
        assert_eq!(doc.attribute(root, "id").unwrap().value, "a");
        let x = doc.attribute(root, "x").unwrap();
        assert_eq!((x.value.as_str(), &text[x.value_span.clone()]), ("A&p;", "&#65;&p;"));
    }

    #[test]
    fn a_broken_file_still_gives_a_tree_and_loses_nothing() {
        for (text, expected) in [
            ("<a><b></a>", "<b> isn't closed before </a>"),
            ("<a></b></a>", "</b> closes nothing: there's no <b> open here"),
            ("<a>", "<a> is never closed"),
            ("<a x=1/>", "The value of x has to be in quotes"),
            ("<a x='1' x='2'/>", "<a> has the attribute x twice"),
            ("<a x='1'y='2'/>", "There has to be a space before y"),
            ("<a x='<'/>", "A < in the value of x has to be written &lt;"),
            ("<a x/>", "The attribute x has no value"),
            ("<a x='1/>", "The value of x is missing its closing '"),
            ("<a <b/></a>", "The tag <a is missing its >"),
            ("<a>1 < 2</a>", "A < in text has to be written &lt;"),
            ("<a>R&D</a>", "An & in text has to be written &amp;"),
            ("<a>&#0;</a>", "This isn't a character XML allows"),
            ("<a>]]></a>", "]]> in text has to be written ]]&gt;"),
            ("<a><!-- a -- b --></a>", "-- isn't allowed inside a comment"),
            ("<a/><b/>", "There can be only one root element"),
            ("<a/>text", "Text outside the root element"),
            (" <?xml version='1.0'?><a/>", "The XML declaration has to be the very first thing in the file"),
            ("<x:a/>", "The prefix x: has no xmlns:x to say what it means"),
            ("", "There's no root element"),
            ("<a><!-- x", "This comment is never closed with -->"),
            ("<!DOCTYPE a [ <!ENTITY", "This DOCTYPE is never closed with >"),
        ] {
            let doc = same(text);
            assert!(doc.errors.iter().any(|e| e.message == expected), "{text}: {:?}", doc.errors);
        }
    }

    #[test]
    fn every_way_to_cut_a_file_short_is_survived() {
        let text = "<?xml version='1.0'?><!DOCTYPE a [<!ENTITY é '\"'>]><a é='&#x41;'><!--x--><![CDATA[é]]>&é;é</a>";
        for (i, _) in text.char_indices() {
            same(&text[..i]);
            same(&text[i..]);
        }
    }

    #[test]
    fn namespaces() {
        let doc = parse("<book xmlns='db' xmlns:xi='inc'><xi:include/><a xmlns=''/></book>");
        assert_eq!(doc.errors, []);
        let root = doc.root().unwrap();
        let kids = &doc.nodes[root].children;
        assert_eq!(doc.namespace(root, ""), Some("db"));
        assert_eq!(doc.namespace(kids[0], "xi"), Some("inc"));
        assert_eq!(doc.namespace(kids[1], ""), None);
    }

    #[test]
    fn escaped_values_read_back_the_same() {
        for value in ["a&b", "\"'<>", "a\tb\nc", "&amp;"] {
            for quote in ['"', '\''] {
                let text = format!("<a x={quote}{}{quote}/>", escape_attribute(value, quote));
                let doc = parse(&text);
                assert_eq!(doc.errors, []);
                assert_eq!(doc.attribute(doc.root().unwrap(), "x").unwrap().value, value);
            }
        }
    }

    /// The same files through another parser: it has to agree on which are well-formed, and on what's in them.
    #[test]
    fn agrees_with_another_parser() {
        for text in [
            "<a b='1' c=\"2\">x<d/>y</a>",
            "<a>&lt;&#xe9;\r\n</a>",
            "<a><![CDATA[<b>]]></a>",
            "<a b='x\ny'/>",
            "<a:b xmlns:a='n' a:c='1'/>",
            "<a><b></a></b>",
            "<a b='1' b='2'/>",
            "<a>&</a>",
            "<a/><a/>",
            "<1/>",
            "< a/>",
            "<a></ a>",
        ] {
            let (ours, theirs) = (parse(text), roxmltree::Document::parse(text));
            assert_eq!(ours.errors.is_empty(), theirs.is_ok(), "{text}: {:?} / {:?}", ours.errors, theirs.err());
            if let Ok(theirs) = theirs {
                let text_of = |d: &Document| -> String {
                    d.nodes.iter().filter_map(|n| match &n.kind {
                        Kind::Text(t) | Kind::CData(t) => Some(t.as_str()),
                        _ => None,
                    }).collect()
                };
                let other: String = theirs.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect();
                assert_eq!(text_of(&ours), other, "{text}");
            }
        }
    }
}

//! What to offer while someone types XML.
//!
//! A tag being typed breaks the file it's in. So the unfinished part is taken out first, the schema is asked what can go
//! there, and the answers are for that part to be replaced with.

use crate::files::Files;
use crate::formats::schemas::{Allowed, allowed_at};
use crate::relaxng::{Name, XML};
use crate::xml::{self, Kind, NodeId, TOP};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferKind {
    Element,
    Attribute,
    Value,
    EndTag,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub kind: OfferKind,
    /// What to show, and to compare with what's typed.
    pub label: String,
    /// What to put in place of the unfinished part. The cursor goes where `cursor` says, in bytes.
    pub text: String,
    pub cursor: usize,
    pub about: Option<String>,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
    /// Where the unfinished part starts. It ends where the cursor is.
    pub from: usize,
    pub offers: Vec<Offer>,
    /// The cursor is in plain text, with no `<` typed. A list that opens by itself there would be in the way of writing, and
    /// Enter would put an element in, so it's only for someone who asks.
    pub only_if_asked: bool,
}

/// What the cursor is in.
#[derive(Debug, PartialEq)]
enum Typing<'t> {
    /// Between tags, or in a tag's name that starts at `<`.
    Element(usize),
    EndTag(usize),
    /// In a tag, in or before a name that starts here.
    Attribute(usize),
    /// In the value of an attribute. The attribute starts at the first place, its value at the second.
    Value(&'t str, usize, usize),
}

/// Works out what's being typed from the tag around it. None in a comment, a declaration and so on.
fn typing(text: &str, place: usize) -> Option<Typing<'_>> {
    let Some(tag) = text[..place].rfind('<') else { return Some(Typing::Element(place)) };
    let typed = &text[tag + 1..place];
    if typed.starts_with(['!', '?']) {
        let end = if typed.starts_with("!--") { "-->" } else { ">" };
        return typed.contains(end).then_some(Typing::Element(place));
    }
    if let Some(name) = typed.strip_prefix('/') {
        return Some(if name.contains('>') { Typing::Element(place) } else { Typing::EndTag(tag) });
    }
    let name = xml::leading_name(typed);
    if name.len() == typed.len() {
        return Some(Typing::Element(tag));
    }
    let mut at = name.len();
    loop {
        at += typed[at..].len() - typed[at..].trim_start().len();
        let rest = &typed[at..];
        if rest.starts_with('>') || rest.starts_with("/>") {
            return Some(Typing::Element(place));
        }
        let name = xml::leading_name(rest);
        if name.len() == rest.len() {
            // right after a value, a space has to come first
            let apart = typed[..at].ends_with(char::is_whitespace);
            return apart.then_some(Typing::Attribute(tag + 1 + at));
        }
        let value = rest[name.len()..].trim_start().strip_prefix('=')?.trim_start();
        let quote = value.chars().next().filter(|q| matches!(q, '"' | '\''))?;
        let start = typed.len() - value.len() + 1;
        match typed[start..].find(quote) {
            Some(end) => at = start + end + 1,
            None => return Some(Typing::Value(name, tag + 1 + at, tag + 1 + start)),
        }
        if name.is_empty() {
            return None;
        }
    }
}

/// The element around a place: the innermost one that starts before it and doesn't end before it.
fn around(doc: &xml::Document, place: usize) -> NodeId {
    let mut at = TOP;
    while let Some(&inner) = doc.nodes[at].children.iter().find(|&&c| {
        let whole = &doc.nodes[c].span;
        let open = doc.element(c).is_some_and(|e| e.end_tag.is_none());
        doc.element(c).is_some() && whole.start < place && (place < whole.end || open && place == whole.end)
    }) {
        at = inner;
    }
    at
}

/// How a name is written at a place, and the declaration it needs, if its namespace isn't known there.
fn written(doc: &xml::Document, at: NodeId, name: &Name) -> (String, String) {
    let (namespace, local) = (&*name.namespace, &*name.local);
    if doc.namespace(at, "").unwrap_or("") == namespace {
        return (local.into(), String::new());
    }
    let mut node = at;
    loop {
        for a in doc.element(node).iter().flat_map(|e| &e.attributes) {
            if let Some(prefix) = a.name.strip_prefix("xmlns:")
                && doc.namespace(at, prefix) == Some(namespace)
            {
                return (format!("{prefix}:{local}"), String::new());
            }
        }
        if node == TOP {
            return (local.into(), format!(" xmlns=\"{namespace}\""));
        }
        node = doc.nodes[node].parent;
    }
}

/// What to offer at a place in a file with this text, which needn't be saved. None if there's nothing to say.
pub fn complete(path: &Path, text: &str, place: usize, files: &mut Files) -> Option<Completion> {
    let typing = typing(text, place)?;
    let (from, cut) = match typing {
        Typing::Element(at) | Typing::EndTag(at) => (at, at..place),
        Typing::Attribute(at) => {
            let rest = &text[place..];
            (at, at..place + xml::leading_name(rest).len())
        }
        Typing::Value(_, attribute, value) => {
            let quote = text[..value].chars().next_back()?;
            // an end quote that isn't there yet mustn't be looked for in the next line
            let rest = text[place..].split(['\n', '<', '>']).next().unwrap_or_default();
            (value, attribute..place + rest.find(quote).map_or(0, |n| n + 1))
        }
    };
    let without = [&text[..cut.start], &text[cut.end..]].concat();
    let doc = xml::parse(&without);
    let inside = around(&doc, cut.start);
    let here = |n: NodeId| doc.nodes[n].children.iter().find(|&&c| {
        let span = &doc.nodes[c].span;
        doc.element(c).is_none() && span.start < cut.start && cut.start < span.end
    });
    if here(inside).is_some_and(|&c| !matches!(doc.nodes[c].kind, Kind::Text(_) | Kind::Stray)) {
        return None;
    }
    if let Typing::EndTag(_) = typing {
        let name = &doc.element(inside)?.name;
        let text = format!("</{name}>");
        let offer = Offer { kind: OfferKind::EndTag, label: name.clone(), cursor: text.len(), text, about: None, required: false };
        return Some(Completion { from, offers: vec![offer], only_if_asked: false });
    }
    let only_if_asked = typing == Typing::Element(place);
    files.set_text(path.into(), without);
    let allowed = allowed_at(path, cut.start, files);
    files.set_text(path.into(), text.into());
    let mut offers = vec![];
    match (allowed?, typing) {
        (Allowed::Content { elements, .. }, Typing::Element(_)) => {
            for choice in elements {
                let (name, declared) = written(&doc, inside, &choice.name);
                let start = format!("<{name}{declared}>");
                let cursor = start.len();
                let text = format!("{start}</{name}>");
                offers.push(Offer { kind: OfferKind::Element, label: name, text, cursor, about: choice.about, required: false });
            }
        }
        (Allowed::Attributes(all), Typing::Attribute(_)) => {
            for choice in all {
                let name = match &*choice.name.namespace {
                    "" => choice.name.local.to_string(),
                    XML => format!("xml:{}", choice.name.local),
                    // its prefix has to be declared first, so only a declared one is offered
                    _ => match written(&doc, inside, &choice.name) {
                        (name, declared) if declared.is_empty() && name.contains(':') => name,
                        _ => continue,
                    },
                };
                let text = format!("{name}=\"\"");
                offers.push(Offer {
                    kind: OfferKind::Attribute,
                    label: name,
                    cursor: text.len() - 1,
                    text,
                    about: None,
                    required: choice.required,
                });
            }
        }
        (Allowed::Attributes(all), Typing::Value(name, ..)) => {
            let (prefix, local) = xml::split_name(name);
            let choice = all.into_iter().find(|a| {
                *a.name.local == *local && if prefix.is_empty() { a.name.namespace.is_empty() } else { !a.name.namespace.is_empty() }
            })?;
            for value in choice.values {
                let text = value.to_string();
                offers.push(Offer { kind: OfferKind::Value, label: text.clone(), cursor: text.len(), text, about: None, required: false });
            }
        }
        _ => return None,
    }
    // what's needed comes first; the rest keeps its order
    offers.sort_by_key(|o| !o.required);
    (!offers.is_empty()).then_some(Completion { from, offers, only_if_asked })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// What's offered at the `|`: where from, and the texts, with a `|` for the cursor.
    fn offered(text: &str) -> (String, Vec<String>) {
        let place = text.find('|').unwrap();
        let text = text.replacen('|', "", 1);
        let path = PathBuf::from(if cfg!(windows) { "C:\\a.dita" } else { "/a.dita" });
        let mut files = Files::new();
        files.set_text(path.clone(), text.clone());
        let Some(c) = complete(&path, &text, place, &mut files) else { return (String::new(), vec![]) };
        assert_eq!(files.read(&path).unwrap().text, text);
        let shown = |o: &Offer| format!("{}|{}", &o.text[..o.cursor], &o.text[o.cursor..]);
        (text[c.from..place].into(), c.offers.iter().map(shown).collect())
    }

    #[test]
    fn elements() {
        let title = ["<title>|</title>".to_string()];
        assert_eq!(offered("<topic id='a'>|</topic>"), ("".into(), title.to_vec()));
        assert_eq!(offered("<topic id='a'><|</topic>"), ("<".into(), title.to_vec()));
        assert_eq!(offered("<topic id='a'>\n  <ti|\n</topic>"), ("<ti".into(), title.to_vec()));
        // the start tag that follows isn't part of it
        assert_eq!(offered("<topic id='a'><ti|<body/></topic>"), ("<ti".into(), title.to_vec()));
        let (from, all) = offered("<topic id='a'><title/><body><p>One <b>two</b> <x|</p></body></topic>");
        assert!(from == "<x" && all.contains(&"<xref>|</xref>".into()) && !all.contains(&"<p>|</p>".into()));
    }

    #[test]
    fn plain_text_is_left_alone() {
        let asked = |text: &str| {
            let path = PathBuf::from(if cfg!(windows) { "C:\\a.dita" } else { "/a.dita" });
            let place = text.find('|').unwrap();
            complete(&path, &text.replacen('|', "", 1), place, &mut Files::new()).unwrap().only_if_asked
        };
        assert!(asked("<topic id='a'><title/><body><p>word|</p></body></topic>"));
        assert!(asked("<topic id='a'><title/><body><p>|</p></body></topic>"));
        assert!(!asked("<topic id='a'><title/><body><p>word <|</p></body></topic>"));
        assert!(!asked("<topic id='a'><title/><body><p |>word</p></body></topic>"));
        assert!(!asked("<topic id='a'><title/><body><p>word</|</body></topic>"));
    }

    #[test]
    fn attributes_and_values() {
        let (from, all) = offered("<topic id='a'><title/><body><note ty|/></body></topic>");
        assert!(from == "ty" && all.contains(&"type=\"|\"".into()), "{from} {all:?}");
        // before the end of the tag is typed, too
        let (from, all) = offered("<topic id='a'><title/><body><note |\n<p/></note></body></topic>");
        assert!(from.is_empty() && all.contains(&"type=\"|\"".into()), "{from} {all:?}");
        let (from, all) = offered("<topic id='a'><title/><body><note type=\"wa|\">x</note></body></topic>");
        assert!(from == "wa" && all.contains(&"warning|".into()) && !all.contains(&"type=\"|\"".into()), "{all:?}");
        assert!(offered("<topic id='a'><title/><body><note type=\"|</body></topic>").1.contains(&"tip|".into()));
        // what's needed comes first
        assert_eq!(offered("<topic |><title/></topic>").1[0], "id=\"|\"");
        // one it has already isn't offered
        assert!(!offered("<topic id='a' |><title/></topic>").1.contains(&"id=\"|\"".into()));
        assert!(offered("<topic |><title/></topic>").1.contains(&"xml:lang=\"|\"".into()));
    }

    #[test]
    fn end_tags() {
        assert_eq!(offered("<topic id='a'><title>T</|"), ("</".into(), vec!["</title>|".into()]));
        assert_eq!(offered("<topic id='a'><title>T</title></to|"), ("</to".into(), vec!["</topic>|".into()]));
    }

    #[test]
    fn nothing_where_nothing_can_go() {
        for text in [
            "<topic id='a'><!-- <| --></topic>",
            "<topic id='a'><title><![CDATA[ | ]]></title></topic>",
            "<!DOCTYPE to|",
            "<topic id='a|'><title/></topic>",
            "<topic id='a'|><title/></topic>",
            "plain|",
        ] {
            assert_eq!(offered(text).1, [""; 0], "{text}");
        }
    }

    #[test]
    fn names_from_other_vocabularies() {
        let of = |more: &str| offered(&format!("<topic id='a'{more}><title/><body><p><svg-container>|</svg-container></p></body></topic>")).1;
        let svg = "http://www.w3.org/2000/svg";
        assert!(of("").contains(&format!("<svg xmlns=\"{svg}\">|</svg>")), "{:?}", of(""));
        assert!(of(&format!(" xmlns:s='{svg}'")).contains(&"<s:svg>|</s:svg>".into()));
    }
}

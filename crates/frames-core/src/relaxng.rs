//! RELAX NG: does a document follow its schema, and what could go at a place in it?
//!
//! It works by "derivatives", as James Clark described (https://relaxng.org/jclark/derivative.html): a pattern says
//! what may come next, and after each thing that comes, a new pattern says what may come after that. That's also why it
//! can answer what can go somewhere, which a yes or no can't.
//!
//! Equal patterns are kept once and known by a number, and each step taken is remembered, so the thousandth paragraph
//! costs almost nothing.
//!
//! It knows only what's in a document that follows RELAX NG. It doesn't look for every mistake in a schema, because the
//! schemas are built in and tested.

use crate::xml::{self, Kind, NodeId, TOP, split_name};
use regex_automata::meta::Regex;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

const RNG: &str = "http://relaxng.org/ns/structure/1.0";
const ANNOTATIONS: &str = "http://relaxng.org/ns/compatibility/annotations/1.0";
const XSD: &str = "http://www.w3.org/2001/XMLSchema-datatypes";
pub const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// A name with its namespace, which is empty when it has none.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Name {
    pub namespace: Rc<str>,
    pub local: Rc<str>,
}

impl Name {
    pub fn new(namespace: &str, local: &str) -> Self {
        Name { namespace: namespace.into(), local: local.into() }
    }
}

// --- Patterns ---------------------------------------------------------------------------------------------------

/// A pattern's number.
type Pat = u32;

const EMPTY: Pat = 0;
const NOTHING: Pat = 1;
const TEXT: Pat = 2;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Pattern {
    Empty,
    /// What nothing matches.
    Nothing,
    Text,
    /// In order of their numbers, each once.
    Choice(Rc<[Pat]>),
    Interleave(Pat, Pat),
    Group(Pat, Pat),
    OneOrMore(Pat),
    List(Pat),
    /// A datatype, by its place in the list, and what's left out of it.
    Data(usize, Option<Pat>),
    Value { kind: Type, text: Rc<str> },
    Attribute(Rc<NameClass>, Pat),
    /// An element, by its place in the list.
    Element(usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum NameClass {
    Name(Name),
    Any(Option<Rc<NameClass>>),
    Namespace(Rc<str>, Option<Rc<NameClass>>),
    Choice(Vec<NameClass>),
}

impl NameClass {
    fn has(&self, name: &Name) -> bool {
        let kept = |except: &Option<Rc<NameClass>>| except.as_ref().is_none_or(|e| !e.has(name));
        match self {
            NameClass::Name(n) => n == name,
            NameClass::Any(except) => kept(except),
            NameClass::Namespace(ns, except) => *ns == name.namespace && kept(except),
            NameClass::Choice(all) => all.iter().any(|c| c.has(name)),
        }
    }

    /// The names it gives one by one. Any name at all, or any in a namespace, isn't among them.
    fn names<'a>(&'a self, out: &mut Vec<&'a Name>) {
        match self {
            NameClass::Name(n) => out.push(n),
            NameClass::Choice(all) => all.iter().for_each(|c| c.names(out)),
            NameClass::Any(_) | NameClass::Namespace(..) => {}
        }
    }
}

#[derive(Debug)]
struct Element {
    class: NameClass,
    content: Pat,
    /// What the schema says it's for.
    about: Option<String>,
}

/// What's true of a pattern, worked out once.
#[derive(Debug, Clone, Copy)]
struct Facts {
    /// It matches when there's nothing.
    empty: bool,
    attributes: bool,
    /// It has text, a value or a datatype in it.
    text: bool,
}

/// The ways an element or attribute can match: what it has to contain, and what may come after it.
type Ways = Rc<[(Pat, Pat)]>;

/// A step that was taken: the pattern, the name that came, and whether something required was skipped.
type Step = (Pat, Rc<Name>, bool);

pub struct Schema {
    patterns: Vec<(Pattern, Facts)>,
    numbers: HashMap<Pattern, Pat>,
    elements: Vec<Element>,
    datatypes: Vec<Datatype>,
    start: Pat,
    element_steps: HashMap<Step, Ways>,
    attribute_steps: HashMap<(Pat, Rc<Name>), Ways>,
    closed: HashMap<(Pat, bool), Pat>,
    names: HashMap<Name, Rc<Name>>,
}

impl Schema {
    fn empty() -> Self {
        let mut s = Schema {
            patterns: vec![],
            numbers: HashMap::new(),
            elements: vec![],
            datatypes: vec![],
            start: NOTHING,
            element_steps: HashMap::new(),
            attribute_steps: HashMap::new(),
            closed: HashMap::new(),
            names: HashMap::new(),
        };
        for p in [Pattern::Empty, Pattern::Nothing, Pattern::Text] {
            s.add(p);
        }
        s
    }

    fn add(&mut self, pattern: Pattern) -> Pat {
        if let Some(&n) = self.numbers.get(&pattern) {
            return n;
        }
        let of = |p: Pat| self.patterns[p as usize].1;
        let both = |a: Facts, b: Facts, empty| Facts { empty, attributes: a.attributes || b.attributes, text: a.text || b.text };
        let plain = Facts { empty: false, attributes: false, text: false };
        let facts = match &pattern {
            Pattern::Empty => Facts { empty: true, ..plain },
            Pattern::Nothing | Pattern::Element(_) => plain,
            Pattern::Text => Facts { empty: true, text: true, ..plain },
            Pattern::Choice(all) => all.iter().fold(plain, |f, &p| both(f, of(p), f.empty || of(p).empty)),
            Pattern::Interleave(a, b) | Pattern::Group(a, b) => both(of(*a), of(*b), of(*a).empty && of(*b).empty),
            Pattern::OneOrMore(p) => of(*p),
            Pattern::List(_) | Pattern::Data(..) | Pattern::Value { .. } => Facts { text: true, ..plain },
            Pattern::Attribute(..) => Facts { attributes: true, ..plain },
        };
        let n = self.patterns.len() as Pat;
        self.patterns.push((pattern.clone(), facts));
        self.numbers.insert(pattern, n);
        n
    }

    fn pattern(&self, p: Pat) -> Pattern {
        self.patterns[p as usize].0.clone()
    }

    fn facts(&self, p: Pat) -> Facts {
        self.patterns[p as usize].1
    }

    fn choice(&mut self, of: impl IntoIterator<Item = Pat>) -> Pat {
        let mut all = BTreeSet::new();
        for p in of {
            match &self.patterns[p as usize].0 {
                Pattern::Nothing => {}
                Pattern::Choice(more) => all.extend(more.iter().copied()),
                _ => drop(all.insert(p)),
            }
        }
        // "or nothing" adds nothing to what can be empty already
        if all.len() > 1 && all.iter().any(|&p| p != EMPTY && self.facts(p).empty) {
            all.remove(&EMPTY);
        }
        match all.len() {
            0 => NOTHING,
            1 => all.pop_first().unwrap_or(NOTHING),
            _ => self.add(Pattern::Choice(all.into_iter().collect())),
        }
    }

    fn group(&mut self, a: Pat, b: Pat) -> Pat {
        match (a, b) {
            (NOTHING, _) | (_, NOTHING) => NOTHING,
            (EMPTY, p) | (p, EMPTY) => p,
            _ => self.add(Pattern::Group(a, b)),
        }
    }

    fn interleave(&mut self, a: Pat, b: Pat) -> Pat {
        match (a, b) {
            (NOTHING, _) | (_, NOTHING) => NOTHING,
            (EMPTY, p) | (p, EMPTY) => p,
            // the order doesn't matter, so one order is enough
            _ => self.add(Pattern::Interleave(a.min(b), a.max(b))),
        }
    }

    fn one_or_more(&mut self, p: Pat) -> Pat {
        match self.patterns[p as usize].0 {
            Pattern::Empty | Pattern::Nothing | Pattern::Text | Pattern::OneOrMore(_) => p,
            _ => self.add(Pattern::OneOrMore(p)),
        }
    }

    fn optional(&mut self, p: Pat) -> Pat {
        self.choice([p, EMPTY])
    }

    fn name(&mut self, name: &Name) -> Rc<Name> {
        if let Some(n) = self.names.get(name) {
            return n.clone();
        }
        let shared = Rc::new(name.clone());
        self.names.insert(name.clone(), shared.clone());
        shared
    }

    // --- Steps --------------------------------------------------------------------------------------------------

    /// What an element with this name has to contain, and what may follow it. With `skipping`, something required that
    /// should have come first may be missing.
    fn element(&mut self, p: Pat, name: &Rc<Name>, skipping: bool) -> Ways {
        let key = (p, name.clone(), skipping);
        if let Some(ways) = self.element_steps.get(&key) {
            return ways.clone();
        }
        let ways = match self.pattern(p) {
            Pattern::Element(e) if self.elements[e].class.has(name) => vec![(self.elements[e].content, EMPTY)],
            Pattern::Choice(all) => all.iter().flat_map(|&q| self.element(q, name, skipping).to_vec()).collect(),
            Pattern::Interleave(a, b) => {
                let mut ways = vec![];
                for (one, other) in [(a, b), (b, a)] {
                    for &(content, rest) in self.element(one, name, skipping).iter() {
                        ways.push((content, self.interleave(rest, other)));
                    }
                }
                ways
            }
            Pattern::Group(a, b) => {
                let mut ways = vec![];
                for &(content, rest) in self.element(a, name, skipping).iter() {
                    ways.push((content, self.group(rest, b)));
                }
                if self.facts(a).empty || skipping && ways.is_empty() {
                    ways.extend(self.element(b, name, skipping).iter());
                }
                ways
            }
            Pattern::OneOrMore(q) => {
                let more = self.optional(p);
                let ways = self.element(q, name, skipping);
                ways.iter().map(|&(content, rest)| (content, self.group(rest, more))).collect()
            }
            _ => vec![],
        };
        let ways = self.merged(ways);
        self.element_steps.insert(key, ways.clone());
        ways
    }

    /// What an attribute with this name has to say, and what's left without it.
    fn attribute(&mut self, p: Pat, name: &Rc<Name>) -> Ways {
        if !self.facts(p).attributes {
            return Rc::new([]);
        }
        let key = (p, name.clone());
        if let Some(ways) = self.attribute_steps.get(&key) {
            return ways.clone();
        }
        let ways = match self.pattern(p) {
            Pattern::Attribute(class, value) if class.has(name) => vec![(value, EMPTY)],
            Pattern::Choice(all) => all.iter().flat_map(|&q| self.attribute(q, name).to_vec()).collect(),
            Pattern::Interleave(a, b) => {
                let mut ways = vec![];
                for (one, other) in [(a, b), (b, a)] {
                    for &(value, rest) in self.attribute(one, name).iter() {
                        ways.push((value, self.interleave(rest, other)));
                    }
                }
                ways
            }
            Pattern::Group(a, b) => {
                let mut ways = vec![];
                for &(value, rest) in self.attribute(a, name).iter() {
                    ways.push((value, self.group(rest, b)));
                }
                for &(value, rest) in self.attribute(b, name).iter() {
                    ways.push((value, self.group(a, rest)));
                }
                ways
            }
            Pattern::OneOrMore(q) => {
                let more = self.optional(p);
                let ways = self.attribute(q, name);
                ways.iter().map(|&(value, rest)| (value, self.group(rest, more))).collect()
            }
            _ => vec![],
        };
        let ways = self.merged(ways);
        self.attribute_steps.insert(key, ways.clone());
        ways
    }

    /// Puts together the ways that ask for the same content.
    fn merged(&mut self, ways: Vec<(Pat, Pat)>) -> Ways {
        let mut by_content: BTreeMap<Pat, Vec<Pat>> = BTreeMap::new();
        for (content, rest) in ways {
            if rest != NOTHING && content != NOTHING {
                by_content.entry(content).or_default().push(rest);
            }
        }
        by_content.into_iter().map(|(content, rest)| (content, self.choice(rest))).collect()
    }

    /// After the last attribute: one that's still required makes the pattern match nothing, or is left out if `anyway`.
    fn close(&mut self, p: Pat, anyway: bool) -> Pat {
        if !self.facts(p).attributes {
            return p;
        }
        if let Some(&done) = self.closed.get(&(p, anyway)) {
            return done;
        }
        let done = match self.pattern(p) {
            Pattern::Attribute(..) => if anyway { EMPTY } else { NOTHING },
            Pattern::Choice(all) => {
                let all: Vec<_> = all.iter().map(|&q| self.close(q, anyway)).collect();
                self.choice(all)
            }
            Pattern::Interleave(a, b) => {
                let (a, b) = (self.close(a, anyway), self.close(b, anyway));
                self.interleave(a, b)
            }
            Pattern::Group(a, b) => {
                let (a, b) = (self.close(a, anyway), self.close(b, anyway));
                self.group(a, b)
            }
            Pattern::OneOrMore(q) => {
                let q = self.close(q, anyway);
                self.one_or_more(q)
            }
            _ => p,
        };
        self.closed.insert((p, anyway), done);
        done
    }

    /// What may come after some text.
    fn text(&mut self, p: Pat, text: &str) -> Pat {
        if !self.facts(p).text {
            return NOTHING;
        }
        match self.pattern(p) {
            Pattern::Text => TEXT,
            Pattern::Choice(all) => {
                let all: Vec<_> = all.iter().map(|&q| self.text(q, text)).collect();
                self.choice(all)
            }
            Pattern::Interleave(a, b) => {
                let (after_a, after_b) = (self.text(a, text), self.text(b, text));
                let both = [self.interleave(after_a, b), self.interleave(a, after_b)];
                self.choice(both)
            }
            Pattern::Group(a, b) => {
                let after = self.text(a, text);
                let first = self.group(after, b);
                let second = if self.facts(a).empty { self.text(b, text) } else { NOTHING };
                self.choice([first, second])
            }
            Pattern::OneOrMore(q) => {
                let after = self.text(q, text);
                let more = self.optional(p);
                self.group(after, more)
            }
            Pattern::Value { kind, text: wanted } => if kind.same(&wanted, text) { EMPTY } else { NOTHING },
            Pattern::Data(n, except) => {
                let fits = self.datatypes[n].has(text) && except.is_none_or(|e| !self.value_fits(e, text));
                if fits { EMPTY } else { NOTHING }
            }
            Pattern::List(mut inside) => {
                for word in words(text) {
                    inside = self.text(inside, word);
                }
                if self.facts(inside).empty { EMPTY } else { NOTHING }
            }
            _ => NOTHING,
        }
    }

    /// Is this a right value for an attribute, or for an element with only text in it?
    fn value_fits(&mut self, p: Pat, text: &str) -> bool {
        let after = self.text(p, text);
        self.facts(after).empty || words(text).next().is_none() && self.facts(p).empty
    }

    // --- What a pattern asks for --------------------------------------------------------------------------------

    /// The elements that may come next.
    fn next_elements(&self, p: Pat, out: &mut BTreeSet<usize>) {
        match &self.patterns[p as usize].0 {
            Pattern::Element(e) => drop(out.insert(*e)),
            Pattern::Choice(all) => all.iter().for_each(|&q| self.next_elements(q, out)),
            Pattern::Interleave(a, b) => {
                self.next_elements(*a, out);
                self.next_elements(*b, out);
            }
            Pattern::Group(a, b) => {
                self.next_elements(*a, out);
                if self.facts(*a).empty {
                    self.next_elements(*b, out);
                }
            }
            Pattern::OneOrMore(q) => self.next_elements(*q, out),
            _ => {}
        }
    }

    /// What has to come, whichever way the rest is filled in: attributes, or else elements. None when it can't be
    /// filled in at all.
    fn required(&self, p: Pat, attributes: bool) -> Option<BTreeSet<Name>> {
        match &self.patterns[p as usize].0 {
            Pattern::Nothing => None,
            Pattern::Attribute(class, _) if attributes => Some(only_name(class)),
            Pattern::Element(e) if !attributes => Some(only_name(&self.elements[*e].class)),
            Pattern::Choice(all) => {
                all.iter().filter_map(|&q| self.required(q, attributes)).reduce(|a, b| a.intersection(&b).cloned().collect())
            }
            Pattern::Interleave(a, b) | Pattern::Group(a, b) => {
                let mut all = self.required(*a, attributes)?;
                all.extend(self.required(*b, attributes)?);
                Some(all)
            }
            Pattern::OneOrMore(q) => self.required(*q, attributes),
            _ => Some(BTreeSet::new()),
        }
    }

    /// The values a pattern gives one by one, and whether those are all there are.
    fn values(&self, p: Pat, out: &mut BTreeSet<Rc<str>>) -> bool {
        match &self.patterns[p as usize].0 {
            Pattern::Value { text, .. } => {
                out.insert(text.clone());
                true
            }
            Pattern::Choice(all) => {
                let mut only = true;
                for &q in all.iter() {
                    only &= self.values(q, out);
                }
                only
            }
            Pattern::Nothing => true,
            _ => false,
        }
    }

    /// The attributes a pattern has, with their values.
    fn attributes(&self, p: Pat, out: &mut BTreeMap<Name, Vec<Pat>>) {
        if !self.facts(p).attributes {
            return;
        }
        match &self.patterns[p as usize].0 {
            Pattern::Attribute(class, value) => {
                let mut names = vec![];
                class.names(&mut names);
                names.into_iter().for_each(|n| out.entry(n.clone()).or_default().push(*value));
            }
            Pattern::Choice(all) => all.iter().for_each(|&q| self.attributes(q, out)),
            Pattern::Interleave(a, b) | Pattern::Group(a, b) => {
                self.attributes(*a, out);
                self.attributes(*b, out);
            }
            Pattern::OneOrMore(q) => self.attributes(*q, out),
            _ => {}
        }
    }

    /// Every content the schema gives an element of this name, wherever it is.
    fn contents_of(&self, name: &Name) -> Vec<Pat> {
        let named = |e: &&Element| {
            let mut names = vec![];
            e.class.names(&mut names);
            names.contains(&name)
        };
        let all: BTreeSet<Pat> = self.elements.iter().filter(named).map(|e| e.content).collect();
        all.into_iter().collect()
    }
}

fn only_name(class: &NameClass) -> BTreeSet<Name> {
    match class {
        NameClass::Name(n) => [n.clone()].into(),
        _ => BTreeSet::new(),
    }
}

// --- Datatypes --------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Type {
    /// Compared as it's written.
    String,
    /// Compared with its spaces tidied.
    Token,
    /// Any address: what makes one wrong is too little to be worth saying.
    AnyUri,
    Name,
    NcName,
    NameToken,
    Language,
    Decimal,
    Integer { least: Option<i128>, most: Option<i128> },
    Date,
    DateTime,
    YearMonth,
    Year,
    Base64,
    Boolean,
    /// One or more of these, with spaces between.
    NcNames,
    NameTokens,
}

#[derive(Debug)]
struct Datatype {
    kind: Type,
    limits: Vec<Limit>,
}

#[derive(Debug)]
enum Limit {
    Pattern(Regex),
    Above(f64),
    AtLeast(f64),
    Below(f64),
    AtMost(f64),
    Length(usize),
    Shortest(usize),
    Longest(usize),
}

/// XML's own spaces, which aren't all of Unicode's.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split([' ', '\t', '\r', '\n']).filter(|w| !w.is_empty())
}

fn tidy(text: &str) -> String {
    words(text).collect::<Vec<_>>().join(" ")
}

impl Type {
    fn named(library: &str, name: &str) -> Option<Type> {
        let whole = |least, most| Some(Type::Integer { least, most });
        match (library, name) {
            ("" | XSD, "string") => Some(Type::String),
            ("" | XSD, "token") => Some(Type::Token),
            (XSD, name) => match name {
                "normalizedString" => Some(Type::String),
                "anyURI" => Some(Type::AnyUri),
                "Name" => Some(Type::Name),
                "NCName" | "ID" | "IDREF" | "ENTITY" => Some(Type::NcName),
                "IDREFS" | "ENTITIES" => Some(Type::NcNames),
                "NMTOKEN" => Some(Type::NameToken),
                "NMTOKENS" => Some(Type::NameTokens),
                "language" => Some(Type::Language),
                "decimal" => Some(Type::Decimal),
                "integer" => whole(None, None),
                "nonNegativeInteger" => whole(Some(0), None),
                "positiveInteger" => whole(Some(1), None),
                "int" => whole(Some(i32::MIN.into()), Some(i32::MAX.into())),
                "unsignedLong" => whole(Some(0), Some(u64::MAX.into())),
                "date" => Some(Type::Date),
                "dateTime" => Some(Type::DateTime),
                "gYearMonth" => Some(Type::YearMonth),
                "gYear" => Some(Type::Year),
                "base64Binary" => Some(Type::Base64),
                "boolean" => Some(Type::Boolean),
                _ => None,
            },
            _ => None,
        }
    }

    /// Do these two mean the same value? The first is the schema's.
    fn same(self, wanted: &str, text: &str) -> bool {
        match self {
            Type::String => wanted == text,
            _ => tidy(wanted) == tidy(text),
        }
    }

    fn has(self, text: &str) -> bool {
        let every = |kind: Type| words(text).next().is_some() && words(text).all(|w| kind.has(w));
        let trimmed = text.trim_matches([' ', '\t', '\r', '\n']);
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        match self {
            Type::String | Type::Token | Type::AnyUri => true,
            Type::Name => name_part(trimmed, true),
            Type::NcName => name_part(trimmed, true) && !trimmed.contains(':'),
            Type::NameToken => name_part(trimmed, false),
            Type::NcNames => every(Type::NcName),
            Type::NameTokens => every(Type::NameToken),
            Type::Language => trimmed.split('-').enumerate().all(|(i, part)| {
                let letters = part.bytes().all(|b| b.is_ascii_alphabetic() || i > 0 && b.is_ascii_digit());
                (1..=8).contains(&part.len()) && letters
            }),
            Type::Decimal => {
                let number = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
                let (whole, part) = number.split_once('.').unwrap_or((number, ""));
                digits(&format!("{whole}{part}"))
            }
            Type::Integer { least, most } => {
                let (minus, number) = match trimmed.strip_prefix('-') {
                    Some(n) => (true, n),
                    None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
                };
                if !digits(number) {
                    return false;
                }
                match number.parse::<i128>() {
                    Ok(n) => {
                        let n = if minus { -n } else { n };
                        least.is_none_or(|l| n >= l) && most.is_none_or(|m| n <= m)
                    }
                    // more digits than any of the limits have
                    Err(_) => if minus { least.is_none() } else { most.is_none() },
                }
            }
            Type::Date => date(trimmed, 3),
            Type::YearMonth => date(trimmed, 2),
            Type::Year => date(trimmed, 1),
            Type::DateTime => trimmed.split_once('T').is_some_and(|(day, time)| {
                let (time, _) = zone(time).unwrap_or(("", ""));
                date_parts(day, 3) && clock(time)
            }),
            Type::Base64 => {
                let all: String = words(trimmed).collect();
                let body = all.trim_end_matches('=');
                all.len().is_multiple_of(4) && all.len() - body.len() <= 2 && body.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
            }
            Type::Boolean => matches!(trimmed, "true" | "false" | "1" | "0"),
        }
    }
}

fn name_part(text: &str, whole: bool) -> bool {
    let first = |c: char| c.is_alphabetic() || c == '_' || c == ':';
    let later = |c: char| first(c) || c.is_numeric() || matches!(c, '-' | '.' | '\u{B7}') || unicode_normalization::char::is_combining_mark(c);
    !text.is_empty() && text.chars().all(later) && (!whole || text.starts_with(first))
}

/// Takes the time zone from the end of a date or time. None when it isn't a right one.
fn zone(text: &str) -> Option<(&str, &str)> {
    if let Some(rest) = text.strip_suffix('Z') {
        return Some((rest, "Z"));
    }
    let Some(at) = text.len().checked_sub(6).filter(|&at| text.is_char_boundary(at)) else { return Some((text, "")) };
    let (rest, zone) = text.split_at(at);
    if !zone.starts_with(['+', '-']) || zone.as_bytes()[3] != b':' {
        return Some((text, ""));
    }
    let (hours, minutes) = (zone[1..3].parse::<u32>().ok()?, zone[4..].parse::<u32>().ok()?);
    (hours < 14 && minutes < 60 || hours == 14 && minutes == 0).then_some((rest, zone))
}

fn date(text: &str, parts: usize) -> bool {
    zone(text).is_some_and(|(day, _)| date_parts(day, parts))
}

/// A year, a year and month, or a whole date.
fn date_parts(text: &str, parts: usize) -> bool {
    let all: Vec<&str> = text.strip_prefix('-').unwrap_or(text).split('-').collect();
    if all.len() != parts || all.iter().any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return false;
    }
    let year = all[0];
    if year.len() < 4 || year.len() > 4 && year.starts_with('0') || year == "0000" || all[1..].iter().any(|p| p.len() != 2) {
        return false;
    }
    let number = |i: usize| all.get(i).map_or(1, |p| p.parse::<u32>().unwrap_or(0));
    // whether a year is a leap year depends only on its last four digits
    let year = year[year.len() - 4..].parse::<u32>().unwrap_or(0);
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match number(1) {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if leap { 29 } else { 28 },
        _ => return false,
    };
    (1..=days).contains(&number(2))
}

fn clock(text: &str) -> bool {
    let (whole, part) = text.split_once('.').unwrap_or((text, "0"));
    let all: Vec<&str> = whole.split(':').collect();
    let two = |s: &&str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
    if all.len() != 3 || !all.iter().all(two) || part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let number = |i: usize| all[i].parse::<u32>().unwrap_or(99);
    number(0) < 24 && number(1) < 60 && number(2) < 60 || whole == "24:00:00" && part.bytes().all(|b| b == b'0')
}

impl Datatype {
    fn has(&self, text: &str) -> bool {
        if !self.kind.has(text) {
            return false;
        }
        let text = if self.kind == Type::String { text.to_string() } else { tidy(text) };
        let number = || text.parse::<f64>().unwrap_or(f64::NAN);
        let long = || text.chars().count();
        self.limits.iter().all(|limit| match limit {
            Limit::Pattern(regex) => regex.is_match(&text),
            Limit::Above(n) => number() > *n,
            Limit::AtLeast(n) => number() >= *n,
            Limit::Below(n) => number() < *n,
            Limit::AtMost(n) => number() <= *n,
            Limit::Length(n) => long() == *n,
            Limit::Shortest(n) => long() >= *n,
            Limit::Longest(n) => long() <= *n,
        })
    }
}

// --- Reading a schema -------------------------------------------------------------------------------------------

/// A file of a schema.
struct File {
    path: String,
    doc: xml::Document,
    /// The namespace of the place that refers to it, for names that don't give one.
    namespace: String,
}

/// An element of a schema.
#[derive(Clone)]
struct At {
    file: Rc<File>,
    id: NodeId,
}

impl At {
    fn name(&self) -> &str {
        split_name(self.file.doc.nodes[self.id].name()).1
    }

    fn attribute(&self, name: &str) -> Option<&str> {
        self.file.doc.attribute(self.id, name).map(|a| a.value.trim())
    }

    /// An attribute that also counts for everything inside its element.
    fn inherited(&self, name: &str) -> Option<String> {
        let mut at = self.id;
        while at != TOP {
            if let Some(a) = self.file.doc.attribute(at, name) {
                return Some(a.value.clone());
            }
            at = self.file.doc.nodes[at].parent;
        }
        None
    }

    fn namespace(&self) -> String {
        self.inherited("ns").unwrap_or_else(|| self.file.namespace.clone())
    }

    fn in_namespace(&self, namespace: &str) -> bool {
        let prefix = split_name(self.file.doc.nodes[self.id].name()).0;
        self.file.doc.namespace(self.id, prefix) == Some(namespace)
    }

    fn elements(&self) -> impl Iterator<Item = At> {
        let all = self.file.doc.nodes[self.id].children.iter();
        all.filter(|&&id| matches!(self.file.doc.nodes[id].kind, Kind::Element(_))).map(|&id| At { id, file: self.file.clone() })
    }

    /// The patterns and names in it, without the notes that a schema may have anywhere.
    fn parts(&self) -> Vec<At> {
        self.elements().filter(|at| at.in_namespace(RNG)).collect()
    }

    fn text(&self) -> String {
        self.file.doc.nodes[self.id].children.iter().filter_map(|&id| match &self.file.doc.nodes[id].kind {
            Kind::Text(t) | Kind::CData(t) => Some(t.as_str()),
            _ => None,
        }).collect()
    }

    fn about(&self) -> Option<String> {
        let note = self.elements().find(|at| at.name() == "documentation" && at.in_namespace(ANNOTATIONS))?;
        Some(tidy(&note.text())).filter(|t| !t.is_empty())
    }

    /// A name as a schema writes it, with a prefix or in the namespace that counts here.
    fn qualified(&self, name: &str, attribute: bool) -> Result<Name, String> {
        match split_name(name) {
            ("", local) if attribute => Ok(Name::new(self.attribute("ns").unwrap_or(""), local)),
            ("", local) => Ok(Name::new(&self.namespace(), local)),
            ("xml", local) => Ok(Name::new(XML, local)),
            (prefix, local) => match self.file.doc.namespace(self.id, prefix) {
                Some(namespace) => Ok(Name::new(namespace, local)),
                None => Err(self.wrong(&format!("the prefix {prefix} isn't declared"))),
            },
        }
    }

    fn wrong(&self, message: &str) -> String {
        format!("{}: {message}", self.file.path)
    }
}

/// The definitions of a grammar, with those of the files it includes.
struct Grammar {
    definitions: HashMap<String, Vec<At>>,
    parent: Option<Rc<Grammar>>,
    /// The definitions worked out so far. None while one is being worked out.
    done: RefCell<HashMap<String, Option<Pat>>>,
}

/// The name that `start` goes by among the definitions. It isn't one that a definition can have.
const START: &str = "<start>";

pub type Read<'a> = &'a dyn Fn(&str) -> Option<String>;

struct Reader<'a> {
    schema: Schema,
    read: Read<'a>,
    /// Elements whose content is still to be worked out. An element can contain itself, so that waits.
    waiting: Vec<(usize, At, Rc<Grammar>)>,
    known: HashMap<(*const File, NodeId, *const Grammar), usize>,
    /// Keeps the files and grammars, whose addresses `known` uses.
    grammars: Vec<Rc<Grammar>>,
    files: Vec<Rc<File>>,
}

impl Schema {
    /// Reads a schema. `read` gives a file's text, by its path from the folder all the files are in.
    pub fn read(path: &str, read: Read) -> Result<Schema, String> {
        let mut reader = Reader { schema: Schema::empty(), read, waiting: vec![], known: HashMap::new(), grammars: vec![], files: vec![] };
        let root = reader.file(path, "")?;
        let start = reader.pattern(&root, None)?;
        while let Some((e, at, grammar)) = reader.waiting.pop() {
            let parts = at.parts();
            let content = &parts[usize::from(at.attribute("name").is_none())..];
            let content = reader.all(content, &Some(grammar))?;
            reader.schema.elements[e].content = content;
        }
        reader.schema.start = start;
        Ok(reader.schema)
    }
}

impl Reader<'_> {
    fn file(&mut self, path: &str, namespace: &str) -> Result<At, String> {
        let text = (self.read)(path).ok_or(format!("{path} is missing"))?;
        let doc = xml::parse(&text);
        if let Some(mistake) = doc.errors.first() {
            return Err(format!("{path}: {}", mistake.message));
        }
        let id = doc.root().ok_or(format!("{path} is empty"))?;
        let file = Rc::new(File { path: path.into(), doc, namespace: namespace.into() });
        self.files.push(file.clone());
        Ok(At { file, id })
    }

    /// The file that an `include` or `externalRef` names.
    fn linked(&mut self, at: &At) -> Result<At, String> {
        let address = at.attribute("href").ok_or(at.wrong("an address is missing"))?;
        let folder = at.file.path.rsplit_once('/').map_or("", |(f, _)| f);
        let mut path: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
        for part in address.split('/') {
            match part {
                "." | "" => {}
                ".." => drop(path.pop()),
                part => path.push(part),
            }
        }
        if at.inherited("xml:base").is_some() {
            return Err(at.wrong("xml:base isn't supported"));
        }
        self.file(&path.join("/"), &at.namespace())
    }

    fn grammar(&mut self, at: &At, parent: Option<Rc<Grammar>>) -> Result<Rc<Grammar>, String> {
        let mut definitions = HashMap::new();
        self.define(at, &mut definitions, 0)?;
        let grammar = Rc::new(Grammar { definitions, parent, done: RefCell::default() });
        self.grammars.push(grammar.clone());
        Ok(grammar)
    }

    /// Finds the definitions in a grammar, or a part of one.
    fn define(&mut self, at: &At, all: &mut HashMap<String, Vec<At>>, depth: usize) -> Result<(), String> {
        if depth > 50 {
            return Err(at.wrong("it includes itself"));
        }
        for part in at.parts() {
            match part.name() {
                "start" => all.entry(START.into()).or_default().push(part),
                "define" => {
                    let name = part.attribute("name").ok_or(part.wrong("a definition has no name"))?.to_string();
                    all.entry(name).or_default().push(part);
                }
                "div" => self.define(&part, all, depth)?,
                "include" => {
                    let mut included = HashMap::new();
                    let file = self.linked(&part)?;
                    self.define(&file, &mut included, depth + 1)?;
                    // what's inside the include replaces what the file has under the same name
                    let mut instead = HashMap::new();
                    self.define(&part, &mut instead, depth + 1)?;
                    included.retain(|name, _| !instead.contains_key(name));
                    for (name, more) in included.into_iter().chain(instead) {
                        all.entry(name).or_default().extend(more);
                    }
                }
                other => return Err(part.wrong(&format!("{other} isn't expected in a grammar"))),
            }
        }
        Ok(())
    }

    fn defined(&mut self, at: &At, name: &str, grammar: Option<Rc<Grammar>>) -> Result<Pat, String> {
        let missing = || at.wrong(&format!("{name} isn't defined"));
        let grammar = grammar.ok_or_else(missing)?;
        match grammar.done.borrow().get(name) {
            Some(Some(p)) => return Ok(*p),
            Some(None) => return Err(at.wrong(&format!("{name} contains itself"))),
            None => {}
        }
        let parts = grammar.definitions.get(name).ok_or_else(missing)?.clone();
        grammar.done.borrow_mut().insert(name.into(), None);
        let mut combine: Option<&str> = None;
        let mut without = 0;
        for part in &parts {
            match part.attribute("combine") {
                None => without += 1,
                Some(how) if combine.is_some_and(|c| c != how) => {
                    return Err(at.wrong(&format!("{name} is combined in two ways")));
                }
                how => combine = how,
            }
        }
        if without > 1 {
            return Err(at.wrong(&format!("{name} is defined twice")));
        }
        let mut done = None;
        for part in &parts {
            let p = self.all(&part.parts(), &Some(grammar.clone()))?;
            done = Some(match (done, combine) {
                (None, _) => p,
                (Some(before), Some("interleave")) => self.schema.interleave(before, p),
                (Some(before), _) => self.schema.choice([before, p]),
            });
        }
        let done = done.unwrap_or(NOTHING);
        grammar.done.borrow_mut().insert(name.into(), Some(done));
        Ok(done)
    }

    /// Patterns one after the other.
    fn all(&mut self, parts: &[At], grammar: &Option<Rc<Grammar>>) -> Result<Pat, String> {
        let each = self.each(parts, grammar)?;
        Ok(each.into_iter().rev().fold(EMPTY, |after, p| self.schema.group(p, after)))
    }

    fn each(&mut self, parts: &[At], grammar: &Option<Rc<Grammar>>) -> Result<Vec<Pat>, String> {
        parts.iter().map(|p| self.pattern(p, grammar.clone())).collect()
    }

    fn pattern(&mut self, at: &At, grammar: Option<Rc<Grammar>>) -> Result<Pat, String> {
        let name = || at.attribute("name").ok_or(at.wrong("a name is missing"));
        Ok(match at.name() {
            "empty" => EMPTY,
            "notAllowed" => NOTHING,
            "text" => TEXT,
            "group" => self.all(&at.parts(), &grammar)?,
            "optional" | "zeroOrMore" | "oneOrMore" => {
                let p = self.all(&at.parts(), &grammar)?;
                let p = if at.name() == "optional" { p } else { self.schema.one_or_more(p) };
                if at.name() == "oneOrMore" { p } else { self.schema.optional(p) }
            }
            "choice" => {
                let each = self.each(&at.parts(), &grammar)?;
                self.schema.choice(each)
            }
            "interleave" => {
                let each = self.each(&at.parts(), &grammar)?;
                each.into_iter().fold(EMPTY, |all, p| self.schema.interleave(all, p))
            }
            "mixed" => {
                let p = self.all(&at.parts(), &grammar)?;
                self.schema.interleave(TEXT, p)
            }
            "list" => {
                let p = self.all(&at.parts(), &grammar)?;
                if p == NOTHING { NOTHING } else { self.schema.add(Pattern::List(p)) }
            }
            "ref" => self.defined(at, name()?, grammar)?,
            "parentRef" => self.defined(at, name()?, grammar.and_then(|g| g.parent.clone()))?,
            "externalRef" => {
                let root = self.linked(at)?;
                // it's a pattern of its own, but a grammar there can refer to the one around it
                self.pattern(&root, grammar)?
            }
            "grammar" => {
                let grammar = self.grammar(at, grammar)?;
                self.defined(at, START, Some(grammar))?
            }
            "element" => {
                let within = grammar.as_ref().map_or(std::ptr::null(), Rc::as_ptr);
                let key = (Rc::as_ptr(&at.file), at.id, within);
                let e = match self.known.get(&key) {
                    Some(&e) => e,
                    None => {
                        let class = self.class_of(at, false)?;
                        let e = self.schema.elements.len();
                        self.schema.elements.push(Element { class, content: NOTHING, about: at.about() });
                        self.known.insert(key, e);
                        let grammar = match grammar {
                            Some(g) => g,
                            None => self.grammar(&At { id: TOP, file: Rc::new(File::none()) }, None)?,
                        };
                        self.waiting.push((e, at.clone(), grammar));
                        e
                    }
                };
                self.schema.add(Pattern::Element(e))
            }
            "attribute" => {
                let class = self.class_of(at, true)?;
                let parts = at.parts();
                let value = &parts[usize::from(at.attribute("name").is_none())..];
                let value = if value.is_empty() { TEXT } else { self.all(value, &grammar)? };
                if value == NOTHING { NOTHING } else { self.schema.add(Pattern::Attribute(Rc::new(class), value)) }
            }
            "value" => {
                let kind = match at.attribute("type") {
                    None => Type::Token,
                    Some(_) => self.datatype(at)?,
                };
                self.schema.add(Pattern::Value { kind, text: at.text().into() })
            }
            "data" => self.data(at, &grammar)?,
            other => return Err(at.wrong(&format!("{other} isn't a pattern"))),
        })
    }

    fn datatype(&self, at: &At) -> Result<Type, String> {
        let name = at.attribute("type").unwrap_or("");
        let library = at.inherited("datatypeLibrary").unwrap_or_default();
        Type::named(&library, name).ok_or(at.wrong(&format!("the datatype {name} isn't supported")))
    }

    fn data(&mut self, at: &At, grammar: &Option<Rc<Grammar>>) -> Result<Pat, String> {
        let kind = self.datatype(at)?;
        let (mut limits, mut except) = (vec![], None);
        for part in at.parts() {
            if part.name() == "except" {
                let each = self.each(&part.parts(), grammar)?;
                except = Some(self.schema.choice(each));
                continue;
            }
            let (name, text) = (part.attribute("name").unwrap_or(""), part.text());
            let number = || text.trim().parse::<f64>().map_err(|_| part.wrong(&format!("{name} has to be a number")));
            let limit = match name {
                "pattern" => {
                    let regex = Regex::new(&format!("^(?:{text})$"));
                    Limit::Pattern(regex.map_err(|_| part.wrong(&format!("the pattern {text} isn't supported")))?)
                }
                "minExclusive" => Limit::Above(number()?),
                "minInclusive" => Limit::AtLeast(number()?),
                "maxExclusive" => Limit::Below(number()?),
                "maxInclusive" => Limit::AtMost(number()?),
                "length" => Limit::Length(number()? as usize),
                "minLength" => Limit::Shortest(number()? as usize),
                "maxLength" => Limit::Longest(number()? as usize),
                _ => return Err(part.wrong(&format!("the limit {name} isn't supported"))),
            };
            limits.push(limit);
        }
        // without limits, one of each kind is enough
        let same = self.schema.datatypes.iter().position(|d| limits.is_empty() && d.kind == kind && d.limits.is_empty());
        let n = same.unwrap_or(self.schema.datatypes.len());
        if same.is_none() {
            self.schema.datatypes.push(Datatype { kind, limits });
        }
        Ok(self.schema.add(Pattern::Data(n, except)))
    }

    /// The names an element or attribute can have.
    fn class_of(&self, at: &At, attribute: bool) -> Result<NameClass, String> {
        if let Some(name) = at.attribute("name") {
            return Ok(NameClass::Name(at.qualified(name, attribute)?));
        }
        let parts = at.parts();
        self.class(parts.first().ok_or(at.wrong("a name is missing"))?)
    }

    fn class(&self, at: &At) -> Result<NameClass, String> {
        let inside = |at: &At| at.parts().iter().map(|p| self.class(p)).collect::<Result<Vec<_>, _>>();
        let except = || match at.parts().first() {
            Some(e) if e.name() == "except" => Ok(Some(Rc::new(NameClass::Choice(inside(e)?)))),
            _ => Ok::<_, String>(None),
        };
        match at.name() {
            "name" => Ok(NameClass::Name(at.qualified(at.text().trim(), false)?)),
            "anyName" => Ok(NameClass::Any(except()?)),
            "nsName" => Ok(NameClass::Namespace(at.namespace().into(), except()?)),
            "choice" => Ok(NameClass::Choice(inside(at)?)),
            other => Err(at.wrong(&format!("{other} isn't a name"))),
        }
    }
}

impl File {
    fn none() -> File {
        File { path: String::new(), doc: xml::parse(""), namespace: String::new() }
    }
}

// --- Checking a document ----------------------------------------------------------------------------------------

pub enum Item<E> {
    Element(E),
    Text(String),
}

pub struct Content<E> {
    pub items: Vec<Item<E>>,
    /// False when something in it couldn't be read, so that what seems to be missing may not be.
    pub whole: bool,
}

/// A document to check.
pub trait Tree {
    type Element: Clone;

    fn name(&self, element: &Self::Element) -> Name;
    fn same(&self, a: &Self::Element, b: &Self::Element) -> bool;
    /// Its attributes with their values, without the ones that declare namespaces.
    fn attributes(&self, element: &Self::Element) -> Vec<(Name, String)>;
    fn content(&mut self, element: &Self::Element) -> Content<Self::Element>;
}

/// Something in a document that its schema doesn't allow.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding<E> {
    pub element: E,
    /// The attribute it's about, if it's about one that is there.
    pub attribute: Option<Name>,
    /// The schema has no element of this name anywhere.
    pub unknown: bool,
    pub message: String,
}

/// Something that can go at a place in a document.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub name: Name,
    /// What the schema says it's for.
    pub about: Option<String>,
}

/// An attribute that an element can still be given.
#[derive(Debug, Clone, PartialEq)]
pub struct AttributeChoice {
    pub name: Name,
    pub required: bool,
    /// The values it can have, if the schema names them.
    pub values: Vec<Rc<str>>,
}

/// How many names a message gives before it stops being of use.
const FEW: usize = 8;

struct Check<'s, 't, T: Tree> {
    schema: &'s mut Schema,
    tree: &'t mut T,
    findings: Vec<Finding<T::Element>>,
    /// The namespace that names are given without.
    usual: Rc<str>,
}

impl Schema {
    /// What in a document its schema doesn't allow. It goes on after each finding, as well as it can.
    pub fn check<T: Tree>(&mut self, tree: &mut T, root: &T::Element) -> Vec<Finding<T::Element>> {
        let mut check = Check::new(self, tree, root);
        let start = [check.schema.start];
        check.child(&mut start.to_vec(), root, None);
        check.findings
    }

    /// Which elements can be put in the last element of `path`, before its child number `before`, and whether text can.
    /// The path starts at the root. An element is left out if what comes after it would no longer be allowed.
    pub fn choices<T: Tree>(&mut self, tree: &mut T, path: &[T::Element], before: usize) -> (Vec<Choice>, bool) {
        let Some(root) = path.first() else { return (vec![], false) };
        let mut check = Check::new(self, tree, root);
        let Some(mut states) = check.contents(path) else { return (vec![], false) };
        let last = &path[path.len() - 1];
        check.attributes(last, &mut states);
        let mut children = vec![];
        for item in check.tree.content(last).items {
            if let Item::Element(e) = item {
                children.push(e);
            }
        }
        let before = before.min(children.len());
        for child in &children[..before] {
            check.child(&mut states, child, None);
        }
        let after: Vec<Rc<Name>> = children[before..].iter().map(|c| check.name(c)).collect();
        let fits_now = check.fits(&states, &after);
        let mut names: BTreeMap<Name, Option<String>> = BTreeMap::new();
        for e in check.next(&states) {
            let element = &check.schema.elements[e];
            let mut all = vec![];
            element.class.names(&mut all);
            for name in all {
                names.entry(name.clone()).or_insert_with(|| element.about.clone());
            }
        }
        let mut choices = vec![];
        for (name, about) in names {
            let shared = check.schema.name(&name);
            let next: Vec<Pat> = states.iter().flat_map(|&s| check.schema.element(s, &shared, false).to_vec()).map(|(_, rest)| rest).collect();
            if !fits_now || check.fits(&next, &after) {
                choices.push(Choice { name, about });
            }
        }
        let text = states.iter().any(|&s| check.schema.text(s, "x") != NOTHING);
        (choices, text)
    }

    /// The attributes that the last element of `path` can still be given.
    pub fn attribute_choices<T: Tree>(&mut self, tree: &mut T, path: &[T::Element]) -> Vec<AttributeChoice> {
        let Some(root) = path.first() else { return vec![] };
        let mut check = Check::new(self, tree, root);
        let Some(mut states) = check.contents(path) else { return vec![] };
        let last = &path[path.len() - 1];
        for (name, value) in check.tree.attributes(last) {
            check.attribute(last, &mut states, &name, &value);
        }
        let mut all = BTreeMap::new();
        states.iter().for_each(|&s| check.schema.attributes(s, &mut all));
        let needed = check.needed(&states, true);
        all.into_iter().map(|(name, patterns)| {
            let mut values = BTreeSet::new();
            for p in patterns {
                check.schema.values(p, &mut values);
            }
            AttributeChoice { required: needed.contains(&name), values: values.into_iter().collect(), name }
        }).collect()
    }
}

impl<'s, 't, T: Tree> Check<'s, 't, T> {
    fn new(schema: &'s mut Schema, tree: &'t mut T, root: &T::Element) -> Self {
        let usual = tree.name(root).namespace;
        Check { schema, tree, findings: vec![], usual }
    }

    fn name(&mut self, element: &T::Element) -> Rc<Name> {
        let name = self.tree.name(element);
        self.schema.name(&name)
    }

    fn report(&mut self, element: &T::Element, attribute: Option<&Name>, message: String) {
        self.findings.push(Finding { element: element.clone(), attribute: attribute.cloned(), unknown: false, message });
    }

    /// What the last element of a path has to contain, whichever way each of them is read.
    fn contents(&mut self, path: &[T::Element]) -> Option<Vec<Pat>> {
        let mut states = vec![self.schema.start];
        for (i, element) in path.iter().enumerate() {
            let name = self.name(element);
            let mut contents: BTreeSet<Pat> = BTreeSet::new();
            for skipping in [false, true] {
                if contents.is_empty() {
                    let ways = states.iter().flat_map(|&s| self.schema.element(s, &name, skipping).to_vec());
                    contents = ways.map(|(content, _)| content).collect();
                }
            }
            if contents.is_empty() {
                contents = self.schema.contents_of(&name).into_iter().collect();
            }
            if contents.is_empty() {
                return None;
            }
            states = contents.into_iter().collect();
            let Some(next) = path.get(i + 1) else { break };
            self.attributes(element, &mut states);
            // Which way it's read can depend on what comes before. A next element that isn't found there leaves it open.
            let position = self.tree.content(element).items.into_iter().filter_map(|i| match i {
                Item::Element(e) => Some(e),
                Item::Text(_) => None,
            }).collect::<Vec<_>>();
            for child in position {
                if self.tree.same(&child, next) {
                    break;
                }
                self.child(&mut states, &child, None);
            }
        }
        Some(states)
    }

    /// Checks an element that has one of these contents, and says for each whether it's a right one. When none is, that
    /// has been reported, and all of them count as right, so that nothing after it is reported because of it.
    fn element(&mut self, element: &T::Element, contents: &[Pat]) -> Vec<bool> {
        let mut states = contents.to_vec();
        self.attributes(element, &mut states);
        let content = self.tree.content(element);
        let has_elements = content.items.iter().any(|i| matches!(i, Item::Element(_)));
        if !has_elements {
            return self.words(element, &states, content);
        }
        let mut text_reported = false;
        for item in &content.items {
            match item {
                Item::Text(t) if words(t).next().is_none() => {}
                Item::Text(t) => {
                    let after: Vec<Pat> = states.iter().map(|&s| self.schema.text(s, t)).collect();
                    if after.iter().any(|&s| s != NOTHING) {
                        states = after;
                    } else if !text_reported && content.whole {
                        text_reported = true;
                        let message = format!("Text isn't allowed directly in {}", self.shown_element(element));
                        self.report(element, None, message);
                    }
                }
                Item::Element(child) => self.child(&mut states, child, Some(element)),
            }
        }
        self.end(element, &states, content.whole)
    }

    /// The end of an element: is everything there that has to be?
    fn end(&mut self, element: &T::Element, states: &[Pat], whole: bool) -> Vec<bool> {
        let right: Vec<bool> = states.iter().map(|&s| self.schema.facts(s).empty).collect();
        if right.contains(&true) {
            return right;
        }
        if whole {
            let mut names: Vec<Name> = self.needed(states, false).into_iter().collect();
            let how = if names.is_empty() { " or " } else { " and " };
            if names.is_empty() {
                names = self.enough(states, None);
            }
            let shown = self.shown_element(element);
            let message = match names.len() {
                0 => format!("{shown} isn't finished: something it needs is missing"),
                1..=FEW => format!("{shown} isn't finished: it still needs {}", self.list(&names, how)),
                _ => format!("{shown} isn't finished: it can't be empty here"),
            };
            self.report(element, None, message);
        }
        vec![true; states.len()]
    }

    /// An element with no elements in it.
    fn words(&mut self, element: &T::Element, states: &[Pat], content: Content<T::Element>) -> Vec<bool> {
        let text: String = content.items.into_iter().filter_map(|i| match i {
            Item::Text(t) => Some(t),
            Item::Element(_) => None,
        }).collect();
        let right: Vec<bool> = states.iter().map(|&s| self.schema.value_fits(s, &text)).collect();
        if right.contains(&true) || !content.whole {
            return if right.contains(&true) { right } else { vec![true; states.len()] };
        }
        let blank = words(&text).next().is_none();
        let after: Vec<Pat> = states.iter().map(|&s| if blank { s } else { self.schema.text(s, &text) }).collect();
        if after.iter().all(|&s| s == NOTHING) {
            let shown = self.shown_element(element);
            let message = if states.iter().any(|&s| self.schema.facts(s).text) {
                format!("{shown} can't contain “{}”{}", short(&text), self.instead(states))
            } else {
                format!("Text isn't allowed directly in {shown}")
            };
            self.report(element, None, message);
            return vec![true; states.len()];
        }
        self.end(element, &after, true)
    }

    fn attributes(&mut self, element: &T::Element, states: &mut Vec<Pat>) {
        for (name, value) in self.tree.attributes(element) {
            self.attribute(element, states, &name, &value);
        }
        let closed: Vec<Pat> = states.iter().map(|&s| self.schema.close(s, false)).collect();
        if closed.iter().any(|&s| s != NOTHING) {
            *states = closed;
            return;
        }
        let names: Vec<Name> = self.needed(states, true).into_iter().collect();
        let shown = self.shown_element(element);
        let message = match names.len() {
            0 => format!("{shown} doesn't have all the attributes it needs"),
            1 => format!("{shown} needs the attribute {}", self.shown(&names[0])),
            _ => {
                let names: Vec<String> = names.iter().map(|n| self.shown(n)).collect();
                format!("{shown} needs the attributes {}", listed(&names, " and "))
            }
        };
        self.report(element, None, message);
        *states = states.iter().map(|&s| self.schema.close(s, true)).collect();
    }

    fn attribute(&mut self, element: &T::Element, states: &mut Vec<Pat>, name: &Name, value: &str) {
        let shared = self.schema.name(name);
        let (mut right, mut anyway, mut values) = (vec![], vec![], vec![]);
        for &s in states.iter() {
            let ways = self.schema.attribute(s, &shared);
            let fits: Vec<Pat> = ways.iter().filter(|(v, _)| self.schema.value_fits(*v, value)).map(|w| w.1).collect();
            right.push(self.schema.choice(fits));
            anyway.push(self.schema.choice(ways.iter().map(|w| w.1)));
            values.extend(ways.iter().map(|w| w.0));
        }
        if right.iter().any(|&s| s != NOTHING) {
            *states = right;
        } else if values.is_empty() {
            let message = format!("{} can't have the attribute {}", self.shown_element(element), self.shown(name));
            self.report(element, Some(name), message);
        } else {
            let message = format!("{} can't be “{}”{}", self.shown(name), short(value), self.instead(&values));
            self.report(element, Some(name), message);
            *states = anyway;
        }
    }

    /// Goes past a child, checking it.
    fn child(&mut self, states: &mut Vec<Pat>, child: &T::Element, parent: Option<&T::Element>) {
        let name = self.name(child);
        let ways: Vec<Ways> = states.iter().map(|&s| self.schema.element(s, &name, false)).collect();
        if ways.iter().any(|w| !w.is_empty()) {
            return self.follow(states, child, &ways);
        }
        // Something that has to come before it may be missing.
        let ways: Vec<Ways> = states.iter().map(|&s| self.schema.element(s, &name, true)).collect();
        if ways.iter().any(|w| !w.is_empty()) {
            let mut missing = self.needed(states, false);
            let rests: Vec<Pat> = ways.iter().flat_map(|w| w.iter().map(|&(_, rest)| rest)).collect();
            let later = self.needed(&rests, false);
            missing.retain(|n| *n != *name && !later.contains(n));
            let mut missing: Vec<Name> = missing.into_iter().collect();
            let how = if missing.is_empty() { " or " } else { " and " };
            if missing.is_empty() {
                missing = self.enough(states, Some(&name));
            }
            let shown = self.shown_element(child);
            let message = match missing.len() {
                1..=FEW => format!("{} is missing before {shown}", self.list(&missing, how)),
                _ => format!("Something is missing before {shown}"),
            };
            self.report(child, None, message);
            return self.follow(states, child, &ways);
        }
        let shown = self.shown_element(child);
        let contents = self.schema.contents_of(&name);
        let mut message = match parent {
            _ if contents.is_empty() => format!("There's no element {shown} in this kind of document"),
            Some(parent) => format!("{shown} isn't allowed here in {}", self.shown_element(parent)),
            None => format!("{shown} can't be the outermost element"),
        };
        let next = self.next_names(states);
        if (1..=FEW).contains(&next.len()) {
            message += &format!(". What can go here: {}", self.list(&next, " or "));
        }
        self.report(child, None, message);
        if contents.is_empty() {
            self.findings.last_mut().expect("it was just reported").unknown = true;
        } else {
            self.element(child, &contents);
        }
    }

    fn follow(&mut self, states: &mut Vec<Pat>, child: &T::Element, ways: &[Ways]) {
        let contents: BTreeSet<Pat> = ways.iter().flat_map(|w| w.iter().map(|&(content, _)| content)).collect();
        let contents: Vec<Pat> = contents.into_iter().collect();
        let right = self.element(child, &contents);
        let fits = |content: Pat| contents.iter().position(|&c| c == content).is_some_and(|i| right[i]);
        *states = ways.iter().map(|w| {
            let rests: Vec<Pat> = w.iter().filter(|&&(content, _)| fits(content)).map(|&(_, rest)| rest).collect();
            self.schema.choice(rests)
        }).collect();
    }

    /// Could these elements come next, going by their names?
    fn fits(&mut self, states: &[Pat], names: &[Rc<Name>]) -> bool {
        let mut states = states.to_vec();
        for name in names {
            states = states.iter().flat_map(|&s| self.schema.element(s, name, false).to_vec()).map(|(_, rest)| rest).collect();
            states.sort();
            states.dedup();
        }
        !states.is_empty()
    }

    fn next(&self, states: &[Pat]) -> BTreeSet<usize> {
        let mut all = BTreeSet::new();
        states.iter().for_each(|&s| self.schema.next_elements(s, &mut all));
        all
    }

    /// The names of what may come next. None if some of it can have any name, because then a list would mislead.
    fn next_names(&self, states: &[Pat]) -> Vec<Name> {
        let mut names = vec![];
        for e in self.next(states) {
            let before = names.len();
            self.schema.elements[e].class.names(&mut names);
            if names.len() == before {
                return vec![];
            }
        }
        let names: BTreeSet<Name> = names.into_iter().cloned().collect();
        names.into_iter().collect()
    }

    /// The elements that would each be enough on its own for this one to follow, or for the end. Without any, all that
    /// can come next.
    fn enough(&mut self, states: &[Pat], then: Option<&Rc<Name>>) -> Vec<Name> {
        let next = self.next_names(states);
        let enough = |check: &mut Self, name: &&Name| {
            let shared = check.schema.name(name);
            let rests: Vec<Pat> = states.iter().flat_map(|&s| check.schema.element(s, &shared, false).to_vec()).map(|w| w.1).collect();
            rests.into_iter().any(|rest| match then {
                Some(then) => !check.schema.element(rest, then, false).is_empty(),
                None => check.schema.facts(rest).empty,
            })
        };
        let some: Vec<Name> = next.iter().filter(|n| enough(self, n)).cloned().collect();
        if some.is_empty() { next } else { some }
    }

    /// The attributes, or else the elements, that are needed whichever way the rest is filled in.
    fn needed(&self, states: &[Pat], attributes: bool) -> BTreeSet<Name> {
        let each = states.iter().filter_map(|&s| self.schema.required(s, attributes));
        each.reduce(|a, b| a.intersection(&b).cloned().collect()).unwrap_or_default()
    }

    /// " It can be: ..." for a value that isn't right.
    fn instead(&self, patterns: &[Pat]) -> String {
        let mut values = BTreeSet::new();
        let mut only = true;
        for &p in patterns {
            only &= self.schema.values(p, &mut values);
        }
        // a value the document can't have meant, such as DITA's -dita-use-conref-target, is still a value
        let values: Vec<String> = values.iter().map(|v| v.to_string()).collect();
        if only && (1..=2 * FEW).contains(&values.len()) { format!(". It can be: {}", listed(&values, " or ")) } else { String::new() }
    }

    fn shown(&self, name: &Name) -> String {
        if *name.namespace == *XML { format!("xml:{}", name.local) } else { name.local.to_string() }
    }

    fn shown_element(&self, element: &T::Element) -> String {
        self.tagged(&self.tree.name(element))
    }

    fn tagged(&self, name: &Name) -> String {
        if name.namespace == self.usual || name.namespace.is_empty() {
            format!("<{}>", name.local)
        } else {
            format!("<{}> of {}", name.local, name.namespace)
        }
    }

    fn list(&self, names: &[Name], how: &str) -> String {
        listed(&names.iter().map(|n| self.tagged(n)).collect::<Vec<_>>(), how)
    }
}

fn listed(all: &[String], how: &str) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{}{how}{last}", first.join(", ")),
    }
}

fn short(text: &str) -> String {
    let text = tidy(text);
    if text.chars().count() <= 40 { text } else { text.chars().take(40).chain(['…']).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A schema with one attribute, of these kinds.
    fn accepts(kinds: &str, value: &str) -> bool {
        let text = format!(
            "<element name='a' xmlns='{RNG}' datatypeLibrary='{XSD}'><attribute name='b'><choice>{kinds}</choice></attribute></element>"
        );
        let mut schema = Schema::read("s", &|_| Some(text.clone())).unwrap();
        let name = schema.name(&Name::new("", "b"));
        let content = schema.elements[0].content;
        let ways = schema.attribute(content, &name);
        ways.iter().any(|w| schema.value_fits(w.0, value))
    }

    #[test]
    fn limits_count_beside_the_same_type_without_them() {
        let plain = "<data type='string'><except><value type='string'>x</value></except></data>";
        let limited = "<data type='string'><param name='pattern'>[0-9]+%</param></data>";
        assert!(accepts(limited, "10%") && !accepts(limited, "ten"));
        assert!(!accepts(&format!("{limited}<data type='integer'/>"), "ten"));
        assert!(accepts(&format!("{plain}{limited}"), "y") && !accepts(&format!("{plain}{limited}"), "x"));
    }

    #[test]
    fn datatypes() {
        for (kind, right, wrong) in [
            ("integer", vec!["0", "-12", " +7 ", "99999999999999999999999999999999999999999999"], vec!["", "1.0", "x", "--1", "1 2"]),
            ("positiveInteger", vec!["1", "99999999999999999999999999999999999999999999"], vec!["0", "-1", "-99999999999999999999999999999999999999999999"]),
            ("decimal", vec!["1", ".5", "5.", "-0.25"], vec![".", "", "1e3"]),
            ("NMTOKEN", vec!["1a", " b-c "], vec!["", "a b", "a,b"]),
            ("NMTOKENS", vec!["1 2"], vec!["", " "]),
            ("NCName", vec!["é1", "_a"], vec!["1a", "a:b", ""]),
            ("language", vec!["en", "en-GB", "x-klingon"], vec!["", "e1", "toolonglanguage"]),
            ("date", vec!["2024-02-29", "2026-12-29Z", "2026-12-29+05:30"], vec!["2026-02-29", "26-01-01", "2026-13-01", "2026-1-1"]),
            ("dateTime", vec!["2026-12-29T24:00:00", "2026-12-29T01:02:03.5-08:00"], vec!["2026-12-29", "2026-12-29T24:00:01", "2026-12-29T1:2:3"]),
            ("gYearMonth", vec!["2026-12"], vec!["2026", "2026-00"]),
            ("gYear", vec!["2026", "-0044"], vec!["26", "0000"]),
            ("boolean", vec!["true", "0"], vec!["yes"]),
        ] {
            let kind = format!("<data type='{kind}'/>");
            right.iter().for_each(|v| assert!(accepts(&kind, v), "{kind} {v}"));
            wrong.iter().for_each(|v| assert!(!accepts(&kind, v), "{kind} {v}"));
        }
    }
}

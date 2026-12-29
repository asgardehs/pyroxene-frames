//! Reading a Markdown file, for MkDocs and for plain Markdown.
//!
//! Everything goes through pulldown-cmark, as in Pyroxene. MkDocs uses Python-Markdown, whose extensions put an
//! indented block under a line such as `!!! note`. CommonMark would read that block as code, so those are taken out
//! first ([`split`]) and their insides read on their own, with a record of where each line came from.

use crate::doc::*;
use crate::reference::{Reference, Role, Target, Written};
use crate::yaml::{self, Yaml};
use pulldown_cmark::{Alignment, BlockQuoteKind, BrokenLink, CodeBlockKind, CowStr, Event, LinkType, Parser, Tag, TagEnd};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HeadingIds {
    /// As GitHub makes them.
    GitHub,
    /// As Python-Markdown's `toc` extension makes them.
    Python,
}

/// Which parts of Markdown beyond the basics a project uses.
#[derive(Debug, Clone)]
pub struct Options {
    pub heading_ids: HeadingIds,
    pub admonitions: bool,
    pub details: bool,
    pub tabs: bool,
    /// `{#id}` after a heading.
    pub attributes: bool,
    pub tables: bool,
    pub footnotes: bool,
    pub definition_lists: bool,
    pub strikethrough: bool,
    pub task_lists: bool,
    /// `> [!NOTE]`
    pub alerts: bool,
}

impl Options {
    /// GitHub's Markdown.
    pub fn github() -> Self {
        Options {
            heading_ids: HeadingIds::GitHub,
            admonitions: false,
            details: false,
            tabs: false,
            attributes: false,
            tables: true,
            footnotes: true,
            definition_lists: false,
            strikethrough: true,
            task_lists: true,
            alerts: true,
        }
    }

    fn parser(&self) -> pulldown_cmark::Options {
        use pulldown_cmark::Options as P;
        let mut o = P::empty();
        o.set(P::ENABLE_TABLES, self.tables);
        o.set(P::ENABLE_FOOTNOTES, self.footnotes);
        o.set(P::ENABLE_DEFINITION_LIST, self.definition_lists);
        o.set(P::ENABLE_STRIKETHROUGH, self.strikethrough);
        o.set(P::ENABLE_TASKLISTS, self.task_lists);
        o.set(P::ENABLE_GFM, self.alerts);
        o
    }
}

/// What a Markdown file holds.
#[derive(Debug, Default)]
pub struct Topic {
    /// From the front matter, or else the first heading when it's a level 1.
    pub title: Option<Inlines>,
    pub has_heading: bool,
    pub blocks: Vec<Block>,
    pub references: Vec<Reference>,
    pub anchors: HashSet<String>,
}

pub fn read(text: &str, path: &Path, options: &Options) -> Topic {
    let (meta, body) = front_matter(text);
    let piece = Piece::whole(text, body);
    let mut definitions = HashMap::new();
    collect_definitions(&piece, options, &mut definitions);

    let mut footnotes = HashMap::new();
    // A footnote may be used before it's written. Once more, when there are any, and they're all known.
    let mut r = Reader::new(path, options, &definitions, footnotes);
    let mut blocks = r.piece(&piece);
    if !r.footnotes.is_empty() {
        footnotes = std::mem::take(&mut r.footnotes);
        r = Reader::new(path, options, &definitions, footnotes);
        blocks = r.piece(&piece);
    }

    let heading = blocks.iter().find_map(|b| match &b.kind {
        BlockKind::Heading(level, title) => Some((*level, title.clone())),
        _ => None,
    });
    let heading = heading.filter(|(level, _)| *level == 1).map(|(_, title)| title);
    let named = meta.as_ref().and_then(|m| m.get("title")).and_then(Yaml::text).filter(|t| !t.trim().is_empty());
    let mut anchors = r.anchors;
    add_written_ids(body_of(text, &piece), options.attributes, &mut anchors);
    Topic {
        has_heading: heading.is_some(),
        title: named.map(|t| vec![Inline::Text(t.to_string())]).or(heading),
        blocks,
        references: r.references,
        anchors,
    }
}

fn body_of<'a>(text: &'a str, piece: &Piece) -> &'a str {
    &text[piece.map.first().map_or(0, |m| m.1)..]
}

/// The front matter, and where the text after it starts.
pub fn front_matter(text: &str) -> (Option<Yaml>, usize) {
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|l| l.trim_end() == "---") else { return (None, 0) };
    let mut at = first.len();
    for line in lines {
        let end = at + line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return match yaml::parse(&text[first.len()..at]) {
                Ok(Some(y)) if matches!(y.kind, yaml::Kind::Map(_)) => (Some(y), end),
                Ok(None) => (None, end),
                _ => (None, 0),
            };
        }
        at = end;
    }
    (None, 0)
}

/// Some of a file's lines, perhaps with an indent taken off, and where in the file each came from.
struct Piece {
    text: String,
    /// Where a line starts here, and where it starts in the file.
    map: Vec<(usize, usize)>,
}

impl Piece {
    fn whole(text: &str, from: usize) -> Piece {
        Piece { text: text[from..].to_string(), map: vec![(0, from)] }
    }

    fn empty() -> Piece {
        Piece { text: String::new(), map: vec![] }
    }

    fn place(&self, at: usize) -> usize {
        let i = self.map.partition_point(|m| m.0 <= at).max(1) - 1;
        self.map.get(i).map_or(at, |(here, there)| there + (at - here))
    }

    /// The same bytes in the file.
    fn span(&self, span: Range<usize>) -> Range<usize> {
        let start = self.place(span.start);
        if span.is_empty() { start..start } else { start..self.place(span.end - 1) + 1 }
    }

    fn push(&mut self, from: &Piece, line: Range<usize>) {
        self.map.push((self.text.len(), from.place(line.start)));
        self.text.push_str(&from.text[line]);
    }
}

enum Part {
    Text(Piece),
    Admonition { kind: String, title: Option<String>, body: Piece },
    Tab { title: String, body: Piece },
}

/// Takes the blocks of Python-Markdown's extensions out of the text around them.
fn split(piece: &Piece, options: &Options) -> Vec<Part> {
    let mut lines = vec![];
    let mut at = 0;
    for line in piece.text.split_inclusive('\n') {
        lines.push(at..at + line.len());
        at += line.len();
    }
    let (mut parts, mut plain) = (vec![], Piece::empty());
    let mut fence: Option<(char, usize)> = None;
    let mut i = 0;
    while i < lines.len() {
        let line = &piece.text[lines[i].clone()];
        let inner = line.trim_start();
        if let Some(c) = inner.chars().next().filter(|c| matches!(c, '`' | '~')) {
            let length = inner.len() - inner.trim_start_matches(c).len();
            match fence {
                Some((open, n)) if open == c && length >= n && inner.trim_start_matches(c).trim().is_empty() => fence = None,
                None if length >= 3 && !(c == '`' && inner[length..].contains('`')) => fence = Some((c, length)),
                _ => {}
            }
        }
        let head = if fence.is_none() { container(line.trim_end(), options) } else { None };
        let Some(head) = head else {
            plain.push(piece, lines[i].clone());
            i += 1;
            continue;
        };
        if !plain.text.is_empty() {
            parts.push(Part::Text(std::mem::replace(&mut plain, Piece::empty())));
        }
        i += 1;
        let mut body = Piece::empty();
        let blank = |l: &Range<usize>| piece.text[l.clone()].trim().is_empty();
        while i < lines.len() {
            // blank lines belong to the block only when more of it follows
            let next = (i..lines.len()).find(|&n| !blank(&lines[n]));
            if !next.is_some_and(|n| indent(&piece.text[lines[n].clone()]).is_some()) {
                break;
            }
            let line = lines[i].clone();
            let cut = indent(&piece.text[line.clone()]).unwrap_or(0);
            body.push(piece, line.start + cut..line.end);
            i += 1;
        }
        parts.push(match head {
            Head::Admonition(kind, title) => Part::Admonition { kind, title, body },
            Head::Tab(title) => Part::Tab { title, body },
        });
    }
    if !plain.text.is_empty() {
        parts.push(Part::Text(plain));
    }
    parts
}

/// How many bytes a line's first four columns of indent are.
fn indent(line: &str) -> Option<usize> {
    if line.starts_with("    ") {
        return Some(4);
    }
    let spaces = line.len() - line.trim_start_matches(' ').len();
    (spaces < 4 && line[spaces..].starts_with('\t')).then_some(spaces + 1)
}

enum Head {
    /// The title is None when it has none on purpose.
    Admonition(String, Option<String>),
    Tab(String),
}

/// Reads `!!! note "Title"`, `??? note`, `???+ note` and `=== "Tab"`.
fn container(line: &str, options: &Options) -> Option<Head> {
    let quoted = |s: &str| s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).map(str::to_string);
    if options.tabs
        && let Some(rest) = line.strip_prefix("===")
    {
        return quoted(rest.trim_start_matches(['!', '+']).trim()).map(Head::Tab);
    }
    let rest = if options.admonitions && line.starts_with("!!!") {
        &line[3..]
    } else if options.details && line.starts_with("???") {
        line[3..].strip_prefix('+').unwrap_or(&line[3..])
    } else {
        return None;
    };
    let (words, title) = match rest.find('"') {
        Some(n) => (&rest[..n], Some(quoted(rest[n..].trim())?)),
        None => (rest, None),
    };
    let kind = words.split_whitespace().next().unwrap_or("");
    let word = |w: &str| w.chars().all(|c| c.is_alphanumeric() || "-_".contains(c));
    if !words.split_whitespace().all(word) || (kind.is_empty() && title.is_none()) {
        return None;
    }
    let kind = if kind.is_empty() { "note" } else { kind }.to_lowercase();
    let title = title.unwrap_or_else(|| capitalized(&kind));
    Some(Head::Admonition(kind, Some(title).filter(|t| !t.is_empty())))
}

pub fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// `[name]: address` lines count for the whole file, whichever part of it they're in.
fn collect_definitions(piece: &Piece, options: &Options, out: &mut HashMap<String, String>) {
    for part in split(piece, options) {
        match part {
            Part::Text(p) => {
                let parser = Parser::new_ext(&p.text, options.parser());
                for (label, definition) in parser.reference_definitions().iter() {
                    out.entry(label.to_lowercase()).or_insert_with(|| definition.dest.to_string());
                }
            }
            Part::Admonition { body, .. } | Part::Tab { body, .. } => collect_definitions(&body, options, out),
        }
    }
}

/// The ids written out in a file's HTML, or in `{#id}`.
fn add_written_ids(text: &str, attributes: bool, anchors: &mut HashSet<String>) {
    for mark in [" id=", " name="] {
        for (i, _) in text.match_indices(mark) {
            let rest = &text[i + mark.len()..];
            if let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\''))
                && let Some(end) = rest[1..].find(quote)
            {
                anchors.insert(rest[1..1 + end].to_string());
            }
        }
    }
    if attributes {
        for (i, _) in text.match_indices('{') {
            if let Some(end) = text[i..].find(['}', '\n']).filter(|&n| text[i + n..].starts_with('}')) {
                anchors.extend(attribute_id(&text[i + 1..i + end]));
            }
        }
    }
}

/// The id in `: #id .class key=value`.
fn attribute_id(list: &str) -> Option<String> {
    let list = list.strip_prefix(':').unwrap_or(list);
    list.split_whitespace().rev().find_map(|w| w.strip_prefix('#')).filter(|id| !id.is_empty()).map(str::to_string)
}

/// `.class`, `#id` or `key=value`, and not some other text in braces.
fn is_attribute_list(list: &str) -> bool {
    let list = list.strip_prefix(':').unwrap_or(list).trim();
    !list.contains(['{', '\n']) && (list.starts_with(['.', '#']) || list.contains('='))
}

struct Reader<'a> {
    path: &'a Path,
    options: &'a Options,
    definitions: &'a HashMap<String, String>,
    known_footnotes: HashMap<String, Vec<Block>>,
    footnotes: HashMap<String, Vec<Block>>,
    references: Vec<Reference>,
    anchors: HashSet<String>,
    /// How many blocks and links deep the reader is.
    depth: usize,
}

/// More than anybody writes. Quotes in quotes could otherwise go on until there's no memory left for them.
const DEEPEST: usize = 100;

/// The parser's events for one piece of text.
struct Events<'a> {
    piece: &'a Piece,
    list: Vec<(Event<'a>, Range<usize>)>,
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(
        path: &'a Path,
        options: &'a Options,
        definitions: &'a HashMap<String, String>,
        known_footnotes: HashMap<String, Vec<Block>>,
    ) -> Self {
        let (references, anchors, footnotes) = Default::default();
        Reader { path, options, definitions, known_footnotes, footnotes, references, anchors, depth: 0 }
    }

    fn piece(&mut self, piece: &Piece) -> Vec<Block> {
        let mut out: Vec<Block> = vec![];
        for part in split(piece, self.options) {
            match part {
                Part::Text(p) => out.extend(self.text(&p)),
                Part::Admonition { kind, title, body } => {
                    let title = title.map(|t| vec![Inline::Text(t)]);
                    out.push(Block::new(BlockKind::Admonition { kind, title, body: self.piece(&body) }));
                }
                Part::Tab { title, body } => {
                    let tab = (vec![Inline::Text(title)], self.piece(&body));
                    match out.last_mut() {
                        Some(Block { kind: BlockKind::Tabs(tabs), .. }) => tabs.push(tab),
                        _ => out.push(Block::new(BlockKind::Tabs(vec![tab]))),
                    }
                }
            }
        }
        out
    }

    fn text(&mut self, piece: &Piece) -> Vec<Block> {
        let known = |link: BrokenLink| {
            self.definitions.get(&link.reference.to_lowercase()).map(|d| (CowStr::from(d.clone()), CowStr::from("")))
        };
        let parser = Parser::new_with_broken_link_callback(&piece.text, self.options.parser(), Some(known));
        for (_, definition) in parser.reference_definitions().iter() {
            let from = piece.text[definition.span.clone()].find("]:").map(|n| definition.span.start + n + 2);
            let written = from.and_then(|n| address(&piece.text, n, &definition.dest));
            self.references.push(reference(piece, Role::Link, &definition.dest, written, definition.span.clone()));
        }
        self.references.sort_by_key(|r| r.span.start);
        let list = parser.into_offset_iter().collect();
        self.blocks(&mut Events { piece, list, at: 0 })
    }

    /// Blocks up to the end of what they're in, which is left to the caller.
    fn blocks(&mut self, e: &mut Events) -> Vec<Block> {
        self.depth += 1;
        let out = if self.depth > DEEPEST {
            vec![Block::new(BlockKind::Para(vec![Inline::Text(skip(e))]))]
        } else {
            self.blocks_here(e)
        };
        self.depth -= 1;
        out
    }

    fn blocks_here(&mut self, e: &mut Events) -> Vec<Block> {
        let mut out = vec![];
        while let Some((event, _)) = e.list.get(e.at) {
            let block = match event.clone() {
                Event::End(_) => break,
                Event::Rule => {
                    e.at += 1;
                    Block::new(BlockKind::Rule)
                }
                Event::Start(tag) if !is_inline(&tag) => match self.block(e, tag) {
                    Some(b) => b,
                    None => continue,
                },
                Event::Html(html) => {
                    e.at += 1;
                    Block::new(BlockKind::Html(html.to_string()))
                }
                _ => {
                    let mut line = self.inlines(e);
                    let id = self.paragraph_id(&mut line);
                    Block::with_id(id, BlockKind::Para(line))
                }
            };
            out.push(block);
        }
        out
    }

    fn block(&mut self, e: &mut Events, tag: Tag) -> Option<Block> {
        e.at += 1;
        let block = match tag {
            Tag::Paragraph => {
                let mut line = self.inlines(e);
                let id = self.paragraph_id(&mut line);
                e.at += 1;
                return Some(Block::with_id(id, BlockKind::Para(line)));
            }
            Tag::Heading { level, .. } => {
                let mut title = self.inlines(e);
                let id = self.heading_id(&mut title);
                e.at += 1;
                return Some(Block::with_id(Some(id), BlockKind::Heading(level as u8, title)));
            }
            Tag::BlockQuote(None) => BlockKind::Quote(self.blocks(e)),
            Tag::BlockQuote(Some(kind)) => {
                let kind = match kind {
                    BlockQuoteKind::Note => "note",
                    BlockQuoteKind::Tip => "tip",
                    BlockQuoteKind::Important => "important",
                    BlockQuoteKind::Warning => "warning",
                    BlockQuoteKind::Caution => "caution",
                };
                let title = Some(vec![Inline::Text(capitalized(kind))]);
                BlockKind::Admonition { kind: kind.into(), title, body: self.blocks(e) }
            }
            Tag::CodeBlock(kind) => {
                let language = match kind {
                    // "python hl_lines=..." and "{.python}" both name the language first
                    CodeBlockKind::Fenced(info) => {
                        let word = info.split([' ', ',', '{', '}', '\t']).find(|w| !w.is_empty()).unwrap_or("");
                        Some(word.trim_start_matches('.').to_string()).filter(|l| !l.is_empty())
                    }
                    CodeBlockKind::Indented => None,
                };
                BlockKind::Code { language, text: self.inlines(e) }
            }
            Tag::HtmlBlock => {
                let mut html = String::new();
                while let Some((Event::Html(h) | Event::Text(h), _)) = e.list.get(e.at) {
                    html.push_str(h);
                    e.at += 1;
                }
                BlockKind::Html(html)
            }
            Tag::List(start) => {
                let mut items = vec![];
                while let Some((Event::Start(Tag::Item), _)) = e.list.get(e.at) {
                    e.at += 1;
                    let checked = match e.list.get(e.at) {
                        Some((Event::TaskListMarker(on), _)) => {
                            e.at += 1;
                            Some(*on)
                        }
                        _ => None,
                    };
                    items.push(Item { id: None, checked, body: self.blocks(e) });
                    e.at += 1;
                }
                BlockKind::List { start, items }
            }
            Tag::FootnoteDefinition(label) => {
                let body = self.blocks(e);
                self.footnotes.insert(label.to_string(), body);
                e.at += 1;
                return None;
            }
            Tag::DefinitionList => {
                let mut list: Vec<Definition> = vec![];
                loop {
                    match e.list.get(e.at).map(|(event, _)| event) {
                        Some(Event::Start(Tag::DefinitionListTitle)) => {
                            e.at += 1;
                            let term = self.inlines(e);
                            list.push(Definition { terms: vec![term], ..Default::default() });
                        }
                        Some(Event::Start(Tag::DefinitionListDefinition)) => {
                            e.at += 1;
                            let body = self.blocks(e);
                            if let Some(d) = list.last_mut() {
                                d.body.extend(body);
                            }
                        }
                        _ => break,
                    }
                    e.at += 1;
                }
                BlockKind::Definitions(list)
            }
            Tag::Table(aligns) => {
                let (mut head, mut body) = (vec![], vec![]);
                while let Some((Event::Start(row @ (Tag::TableHead | Tag::TableRow)), _)) = e.list.get(e.at) {
                    let header = *row == Tag::TableHead;
                    e.at += 1;
                    let mut cells = vec![];
                    while let Some((Event::Start(Tag::TableCell), _)) = e.list.get(e.at) {
                        e.at += 1;
                        let align = match aligns.get(cells.len()) {
                            Some(Alignment::Left) => Some("left"),
                            Some(Alignment::Center) => Some("center"),
                            Some(Alignment::Right) => Some("right"),
                            _ => None,
                        };
                        let body = vec![Block::new(BlockKind::Para(self.inlines(e)))];
                        cells.push(Cell { align, header, body, ..Default::default() });
                        e.at += 1;
                    }
                    if header { head.push(cells) } else { body.push(cells) }
                    e.at += 1;
                }
                BlockKind::Table { title: None, head, body }
            }
            _ => BlockKind::Group(self.blocks(e)),
        };
        // the end of this block
        e.at += 1;
        Some(Block::new(block))
    }

    /// Text, links and the like, up to the end of what they're in or the next block. The end is left to the caller.
    fn inlines(&mut self, e: &mut Events) -> Inlines {
        self.depth += 1;
        let out = if self.depth > DEEPEST { vec![Inline::Text(skip(e))] } else { self.inlines_here(e) };
        self.depth -= 1;
        out
    }

    fn inlines_here(&mut self, e: &mut Events) -> Inlines {
        let mut out: Inlines = vec![];
        while let Some((event, span)) = e.list.get(e.at).cloned() {
            let inline = match event {
                Event::End(_) | Event::Rule => break,
                Event::Start(tag) if !is_inline(&tag) => break,
                Event::Start(tag) => {
                    e.at += 1;
                    self.inline(e, tag, span)
                }
                Event::Text(t) => {
                    let mut t = t;
                    // [a button](x.md){ .button }
                    if self.options.attributes
                        && matches!(out.last(), Some(Inline::Styled(..) | Inline::Link { .. } | Inline::Image { .. }))
                        && let Some((list, rest)) = t.strip_prefix('{').and_then(|l| l.split_once('}'))
                        && is_attribute_list(list)
                    {
                        out.extend(attribute_id(list).map(Inline::Anchor));
                        t = rest.to_string().into();
                    }
                    if let Some(Inline::Text(before)) = out.last_mut() {
                        before.push_str(&t);
                        e.at += 1;
                        continue;
                    }
                    Inline::Text(t.to_string())
                }
                Event::Code(t) => Inline::Styled(Style::Code, vec![Inline::Text(t.to_string())]),
                Event::InlineMath(t) | Event::DisplayMath(t) => Inline::Text(t.to_string()),
                Event::Html(t) | Event::InlineHtml(t) => Inline::Html(t.to_string()),
                Event::FootnoteReference(label) => {
                    Inline::Footnote(self.known_footnotes.get(label.as_ref()).cloned().unwrap_or_default())
                }
                Event::SoftBreak => Inline::Text("\n".into()),
                Event::HardBreak => Inline::Break,
                Event::TaskListMarker(on) => Inline::Text(if on { "[x] " } else { "[ ] " }.into()),
            };
            e.at += 1;
            out.push(inline);
        }
        out
    }

    /// Something with inlines inside it. Stops at its end, which is left to the caller.
    fn inline(&mut self, e: &mut Events, tag: Tag, span: Range<usize>) -> Inline {
        let style = match tag {
            Tag::Link { link_type, dest_url, .. } => {
                let first = e.at;
                let body = self.inlines(e);
                let to = self.link(e, first, Role::Link, link_type, &dest_url, span);
                return Inline::Link { to, body };
            }
            Tag::Image { link_type, dest_url, .. } => {
                let first = e.at;
                let alt = plain(&self.inlines(e));
                let to = self.link(e, first, Role::Image, link_type, &dest_url, span);
                return Inline::Image { to, alt };
            }
            Tag::Emphasis => Style::Emphasis,
            Tag::Strikethrough => Style::Strike,
            Tag::Superscript => Style::Superscript,
            Tag::Subscript => Style::Subscript,
            _ => Style::Strong,
        };
        Inline::Styled(style, self.inlines(e))
    }

    /// Notes what a link or image refers to. `first` is the event its text starts with, and the reader is at its end.
    fn link(&mut self, e: &Events, first: usize, role: Role, kind: LinkType, to: &str, span: Range<usize>) -> Target {
        let value = match kind {
            LinkType::Email => format!("mailto:{}", to.trim_start_matches("mailto:")),
            _ => to.to_string(),
        };
        let mut target = Reference { role, value, span: 0..0, written: Written::Unknown, base: None }.target(self.path);
        if kind == LinkType::Inline {
            let text_end = e.list[first..e.at].iter().map(|(_, s)| s.end).max();
            let from = text_end.unwrap_or(span.start + if role == Role::Image { 2 } else { 1 });
            let open = e.piece.text[from..span.end].find("](").map(|n| from + n + 2);
            let written = open.and_then(|n| address(&e.piece.text, n, to));
            self.references.push(reference(e.piece, role, to, written, span));
        } else if matches!(kind, LinkType::Autolink) {
            target = Target::External(to.to_string());
        }
        target
    }

    /// Takes `{: #id .class }` off the end of a paragraph, where it has a line of its own.
    fn paragraph_id(&mut self, line: &mut Inlines) -> Option<String> {
        let Some(Inline::Text(last)) = line.last_mut().filter(|_| self.options.attributes) else { return None };
        let start = last.rfind('\n')?;
        let list = last[start..].trim().strip_prefix('{')?.strip_suffix('}').filter(|l| is_attribute_list(l))?;
        let id = attribute_id(list);
        last.truncate(start);
        if last.is_empty() {
            line.pop();
        }
        id
    }

    fn heading_id(&mut self, title: &mut Inlines) -> String {
        if self.options.attributes
            && let Some(Inline::Text(last)) = title.last_mut()
            && let Some(open) = last.rfind('{').filter(|_| last.trim_end().ends_with('}'))
        {
            let list = last.trim_end();
            let id = attribute_id(&list[open + 1..list.len() - 1]);
            last.truncate(open);
            last.truncate(last.trim_end().len());
            if let Some(id) = id {
                self.anchors.insert(id.clone());
                return id;
            }
        }
        let text = plain(title);
        let id = match self.options.heading_ids {
            HeadingIds::GitHub => github_id(&text),
            HeadingIds::Python => python_id(&text),
        };
        let id = match self.options.heading_ids {
            _ if !id.is_empty() && !self.anchors.contains(&id) => id,
            HeadingIds::GitHub => (1..).map(|n| format!("{id}-{n}")).find(|i| !self.anchors.contains(i)).unwrap(),
            HeadingIds::Python => next_python_id(id, &self.anchors),
        };
        self.anchors.insert(id.clone());
        id
    }
}

/// Goes past everything up to the end of what it's in, keeping only the words.
fn skip(e: &mut Events) -> String {
    let (mut depth, mut words) = (0, String::new());
    while let Some((event, _)) = e.list.get(e.at) {
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) if depth == 0 => break,
            Event::End(_) => depth -= 1,
            Event::Text(t) | Event::Code(t) => words.push_str(t),
            _ => words.push(' '),
        }
        e.at += 1;
    }
    words
}

fn is_inline(tag: &Tag) -> bool {
    let end = tag.to_end();
    matches!(
        end,
        TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Superscript | TagEnd::Subscript | TagEnd::Link | TagEnd::Image
    )
}

fn reference(piece: &Piece, role: Role, to: &str, written: Option<(Range<usize>, bool)>, whole: Range<usize>) -> Reference {
    let (span, written) = match written {
        Some((span, angle)) => (span, Written::Markdown { angle }),
        None => (whole, Written::Unknown),
    };
    Reference { role, value: to.to_string(), span: piece.span(span), written, base: None }
}

/// Where a link's address is written, looking from just after `](` or `]:`, and whether it's in `< >`. None when
/// what's there doesn't say the address the parser found.
fn address(text: &str, from: usize, expected: &str) -> Option<(Range<usize>, bool)> {
    let rest = &text[from..];
    let start = from + rest.len() - rest.trim_start().len();
    let rest = &text[start..];
    let angle = rest.starts_with('<');
    let (mut depth, mut escaped, mut end) = (0, false, rest.len());
    for (i, c) in rest.char_indices().skip(angle as usize) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '>' if angle => {
                end = i;
                break;
            }
            _ if angle => {}
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            c if c == ')' || c.is_whitespace() => {
                end = i;
                break;
            }
            _ => {}
        }
    }
    let span = start + angle as usize..start + end;
    let raw = text.get(span.clone())?;
    (raw == expected || raw.contains(['\\', '&'])).then_some((span, angle))
}

/// The id GitHub gives a heading.
fn github_id(text: &str) -> String {
    let kept = text.to_lowercase();
    let kept = kept.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
    kept.map(|c| if c == ' ' { '-' } else { c }).collect()
}

/// The id Python-Markdown gives a heading: ASCII only, with each run of spaces and hyphens as one hyphen.
fn python_id(text: &str) -> String {
    let ascii: String = text.nfkd().filter(|c| c.is_ascii()).collect();
    let kept: String = ascii.chars().filter(|c| c.is_ascii_alphanumeric() || c.is_whitespace() || matches!(c, '-' | '_')).collect();
    let mut out = String::new();
    for c in kept.trim().to_lowercase().chars() {
        if c == '-' || c.is_whitespace() {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Python-Markdown adds `_1`, and counts on from a number that's there already.
fn next_python_id(mut id: String, taken: &HashSet<String>) -> String {
    while taken.contains(&id) || id.is_empty() {
        let counted = id.rsplit_once('_').and_then(|(stem, n)| {
            let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| n.parse::<u64>().ok()).flatten().map(|n| format!("{stem}_{}", n + 1))
        });
        id = counted.unwrap_or_else(|| format!("{id}_1"));
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mkdocs() -> Options {
        let on = true;
        Options { heading_ids: HeadingIds::Python, admonitions: on, details: on, tabs: on, attributes: on, definition_lists: on, ..Options::github() }
    }

    /// Each reference's text in the file, and what it says.
    fn found<'a>(text: &'a str, t: &Topic) -> Vec<(&'a str, String)> {
        t.references.iter().map(|r| (&text[r.span.clone()], r.value.clone())).collect()
    }

    #[test]
    fn links_are_found_where_they_are_written() {
        let text = "[a](x.md) ![i [n]](<a b.png> \"t\") [`c`]( y(1).md 't') [](z.md) [r][Ref] [e](a\\_b.md) <http://q>\n\n\
                    [![alt](in.png)](out.md)\n\n> - [q\n>   r](deep.md)\n\n[ref]: <d e.md> 'x'\n";
        let t = read(text, Path::new("/p/t.md"), &Options::github());
        let expected = ["x.md", "a b.png", "y(1).md", "z.md", "a\\_b.md", "in.png", "out.md", "deep.md", "d e.md"];
        let mut written: Vec<_> = found(text, &t).into_iter().map(|(w, _)| w).collect();
        written.sort();
        let mut expected = expected.to_vec();
        expected.sort();
        assert_eq!(written, expected);
        assert!(t.references.iter().all(|r| r.written != Written::Unknown));
        assert!(t.references.iter().any(|r| r.value == "a_b.md"));
    }

    #[test]
    fn code_is_not_links() {
        let text = "`[a](b.md)`\n\n```\n[a](b.md)\n!!! note\n    x\n```\n\n    [a](b.md)\n";
        let t = read(text, Path::new("/p/t.md"), &mkdocs());
        assert!(t.references.is_empty());
        assert!(!t.blocks.iter().any(|b| matches!(b.kind, BlockKind::Admonition { .. })));
    }

    #[test]
    fn admonitions_and_tabs_hold_links_at_their_real_place() {
        let text = "---\ntitle: T\n---\n# H\n\n!!! warning \"Hot é\"\n    See [a](é.md).\n\n    ??? note\n        [b][r]\n\nafter\n\n\
                    === \"One\"\n    [c](c.md)\n\n=== \"Two\"\n    ```\n    x\n    ```\n\n[r]: b.md\n";
        let t = read(text, Path::new("/p/t.md"), &mkdocs());
        let mut written = found(text, &t);
        written.sort();
        assert_eq!(written, [("b.md", "b.md".to_string()), ("c.md", "c.md".into()), ("é.md", "é.md".into())]);
        let BlockKind::Admonition { kind, title, body } = &t.blocks[1].kind else { panic!("{:?}", t.blocks[1]) };
        assert_eq!((kind.as_str(), plain(title.as_ref().unwrap())), ("warning", "Hot é".to_string()));
        let BlockKind::Admonition { body: inner, .. } = &body[1].kind else { panic!("{body:?}") };
        let to = Target::Place { file: "/p/b.md".into(), anchor: None };
        assert_eq!(targets(inner), [&to]);
        let BlockKind::Tabs(tabs) = &t.blocks[3].kind else { panic!("{:?}", t.blocks[3]) };
        assert_eq!(tabs.len(), 2);
        assert!(matches!(&tabs[1].1[0].kind, BlockKind::Code { .. }));
        assert_eq!(plain(&t.title.unwrap()), "T");
    }

    #[test]
    fn heading_ids() {
        let ids = |text: &str, o: &Options| -> Vec<String> {
            read(text, Path::new("/t.md"), o).blocks.into_iter().filter_map(|b| b.id).collect()
        };
        let text = "# Été & `a_b` - c!\n\n# A\n\n# A\n\n# 日本\n";
        assert_eq!(ids(text, &mkdocs()), ["ete-a_b-c", "a", "a_1", "_1"]);
        assert_eq!(ids(text, &Options::github()), ["été--a_b---c", "a", "a-1", "日本"]);
        assert_eq!(ids("# A {#x}\n\n# B {: #y .c }\n", &mkdocs()), ["x", "y"]);
        assert_eq!(ids("# A {#x}\n", &Options::github()), ["a-x"]);
    }

    #[test]
    fn attribute_lists_are_not_text() {
        let t = read("[a](b.md){ .button #x } and {this}\n\nText\n{: #y }\n", Path::new("/t.md"), &mkdocs());
        let BlockKind::Para(line) = &t.blocks[0].kind else { panic!() };
        assert_eq!((plain(line), &line[1]), ("a and {this}".to_string(), &Inline::Anchor("x".into())));
        assert_eq!(t.blocks[1], Block::with_id(Some("y".into()), BlockKind::Para(vec![Inline::Text("Text".into())])));
    }

    #[test]
    fn very_deep_quotes_are_survived() {
        let t = read(&format!("{} deep\n", ">".repeat(20_000)), Path::new("/t.md"), &Options::github());
        assert_eq!(t.blocks.len(), 1);
        read(&"*a ".repeat(20_000), Path::new("/t.md"), &Options::github());
        read(&format!("{}a{}", "**".repeat(5_000), "**".repeat(5_000)), Path::new("/t.md"), &Options::github());
    }

    #[test]
    fn a_rule_at_the_top_is_not_front_matter() {
        let t = read("---\n\nText\n\n---\n", Path::new("/t.md"), &Options::github());
        assert_eq!(t.blocks[0].kind, BlockKind::Rule);
        assert_eq!(front_matter("---\r\na: 1\r\n---\r\nx").1, 16);
    }

    #[test]
    fn footnotes_go_where_they_are_used() {
        let t = read("a[^1]\n\n[^1]: note\n", Path::new("/t.md"), &Options::github());
        let BlockKind::Para(p) = &t.blocks[0].kind else { panic!() };
        assert!(matches!(&p[1], Inline::Footnote(b) if b.len() == 1), "{p:?}");
        assert_eq!(t.blocks.len(), 1);
    }
}

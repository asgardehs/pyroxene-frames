//! What a topic says, in a form every format can be read into and every output can be made from.
//!
//! This goes one way only. DITA and DocBook say more than this can hold, so it's for showing and publishing a topic,
//! never for saving one: edits are made in the source (see `files::Edit`).

use crate::reference::Target;
use std::collections::HashSet;

pub type Inlines = Vec<Inline>;

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// What a link can point at, as the page will name it.
    pub id: Option<String>,
    pub kind: BlockKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BlockKind {
    Heading(u8, Inlines),
    Para(Inlines),
    /// Numbered from a start, or bulleted.
    List { start: Option<u64>, items: Vec<Item> },
    Definitions(Vec<Definition>),
    Code { language: Option<String>, text: Inlines },
    Quote(Vec<Block>),
    /// A note, tip, warning and so on; `kind` is the word for it, in lower case.
    Admonition { kind: String, title: Option<Inlines>, body: Vec<Block> },
    Table { title: Option<Inlines>, head: Vec<Row>, body: Vec<Row> },
    Figure { title: Option<Inlines>, body: Vec<Block> },
    Tabs(Vec<(Inlines, Vec<Block>)>),
    Group(Vec<Block>),
    Rule,
    /// HTML from a Markdown file.
    Html(String),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Item {
    pub id: Option<String>,
    /// For a task list.
    pub checked: Option<bool>,
    pub body: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Definition {
    pub id: Option<String>,
    pub terms: Vec<Inlines>,
    pub body: Vec<Block>,
}

pub type Row = Vec<Cell>;

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub columns: usize,
    pub rows: usize,
    pub align: Option<&'static str>,
    pub header: bool,
    pub body: Vec<Block>,
}

impl Default for Cell {
    fn default() -> Self {
        Cell { columns: 1, rows: 1, align: None, header: false, body: vec![] }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(String),
    Styled(Style, Inlines),
    Link { to: Target, body: Inlines },
    Image { to: Target, alt: String },
    Break,
    /// A place a link can point at.
    Anchor(String),
    Footnote(Vec<Block>),
    Html(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Emphasis,
    Strong,
    Code,
    Strike,
    Underline,
    Subscript,
    Superscript,
    /// Part of a user interface, such as a button's name.
    Interface,
    Key,
    /// Something the reader fills in.
    Placeholder,
    Quote,
    Cite,
}

impl Block {
    pub fn new(kind: BlockKind) -> Self {
        Block { id: None, kind }
    }

    pub fn with_id(id: Option<String>, kind: BlockKind) -> Self {
        Block { id, kind }
    }
}

/// The words alone.
pub fn plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    add_plain(inlines, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn add_plain(inlines: &[Inline], out: &mut String) {
    for i in inlines {
        match i {
            Inline::Text(t) => out.push_str(t),
            Inline::Styled(_, body) | Inline::Link { body, .. } => add_plain(body, out),
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::Break => out.push(' '),
            Inline::Anchor(_) | Inline::Footnote(_) | Inline::Html(_) => {}
        }
    }
}

/// Something in a document, for looking through all of it.
enum Part<'a> {
    Block(&'a Block),
    Inline(&'a Inline),
    /// The id of a list item or a definition.
    Id(&'a str),
}

fn visit<'a>(blocks: &'a [Block], see: &mut dyn FnMut(Part<'a>)) {
    use BlockKind::*;
    for block in blocks {
        see(Part::Block(block));
        match &block.kind {
            Heading(_, line) | Para(line) | Code { text: line, .. } => visit_line(line, see),
            List { items, .. } => {
                for item in items {
                    item.id.iter().for_each(|i| see(Part::Id(i)));
                    visit(&item.body, see);
                }
            }
            Quote(body) | Group(body) => visit(body, see),
            Definitions(list) => {
                for d in list {
                    d.id.iter().for_each(|i| see(Part::Id(i)));
                    d.terms.iter().for_each(|t| visit_line(t, see));
                    visit(&d.body, see);
                }
            }
            Admonition { title, body, .. } | Figure { title, body } => {
                title.iter().for_each(|t| visit_line(t, see));
                visit(body, see);
            }
            Table { title, head, body } => {
                title.iter().for_each(|t| visit_line(t, see));
                head.iter().chain(body).flatten().for_each(|c| visit(&c.body, see));
            }
            Tabs(tabs) => {
                for (title, body) in tabs {
                    visit_line(title, see);
                    visit(body, see);
                }
            }
            Rule | Html(_) => {}
        }
    }
}

fn visit_line<'a>(line: &'a [Inline], see: &mut dyn FnMut(Part<'a>)) {
    for inline in line {
        see(Part::Inline(inline));
        match inline {
            Inline::Styled(_, body) | Inline::Link { body, .. } => visit_line(body, see),
            Inline::Footnote(body) => visit(body, see),
            _ => {}
        }
    }
}

/// Every link and image in some blocks.
pub fn targets(blocks: &[Block]) -> Vec<&Target> {
    let mut out = vec![];
    visit(blocks, &mut |part| {
        if let Part::Inline(Inline::Link { to, .. } | Inline::Image { to, .. }) = part {
            out.push(to);
        }
    });
    out
}

/// Every id in some blocks.
pub fn ids(blocks: &[Block]) -> HashSet<&str> {
    let mut out = HashSet::new();
    visit(blocks, &mut |part| match part {
        Part::Block(Block { id: Some(id), .. }) | Part::Inline(Inline::Anchor(id)) => drop(out.insert(id.as_str())),
        Part::Id(id) => drop(out.insert(id)),
        _ => {}
    });
    out
}

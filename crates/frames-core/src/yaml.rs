//! YAML with the place of every value, for mkdocs.yml.

use saphyr_parser::{Event, Parser, ScalarStyle};
use std::collections::HashMap;
use std::ops::Range;

#[derive(Debug, Clone)]
pub struct Yaml {
    /// Where it's written, for a value with its quotes.
    pub span: Range<usize>,
    pub kind: Kind,
    /// Has a tag, such as `!ENV`, that gives it a meaning only its own program knows.
    pub tagged: bool,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Text { value: String, quote: Option<char>, block: bool },
    List(Vec<Yaml>),
    Map(Vec<(Yaml, Yaml)>),
}

impl Yaml {
    pub fn get(&self, key: &str) -> Option<&Yaml> {
        match &self.kind {
            Kind::Map(entries) => entries.iter().find(|(k, _)| k.text() == Some(key)).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match &self.kind {
            Kind::Text { value, .. } => Some(value),
            _ => None,
        }
    }

    pub fn list(&self) -> &[Yaml] {
        match &self.kind {
            Kind::List(items) => items,
            _ => &[],
        }
    }
}

/// Reads the first document in a file. None when the file is empty. An error is a place and what is wrong there.
pub fn parse(text: &str) -> Result<Option<Yaml>, (usize, String)> {
    // The parser counts characters, and edits count bytes.
    let mut bytes: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    bytes.push(text.len());
    let byte = |n: usize| bytes[n.min(bytes.len() - 1)];

    let mut parser = Parser::new_from_str(text);
    let mut anchors: HashMap<usize, Yaml> = HashMap::new();
    let mut open: Vec<(Yaml, usize, Option<Yaml>)> = vec![];
    while let Some(event) = parser.next_event() {
        let (event, span) = event.map_err(|e| (byte(e.marker().index()), e.info().to_string()))?;
        let span = byte(span.start.index())..byte(span.end.index());
        let (done, anchor) = match event {
            Event::Scalar(value, style, anchor, tag) => {
                let quote = match style {
                    ScalarStyle::SingleQuoted => Some('\''),
                    ScalarStyle::DoubleQuoted => Some('"'),
                    _ => None,
                };
                let block = matches!(style, ScalarStyle::Literal | ScalarStyle::Folded);
                let kind = Kind::Text { value: value.into_owned(), quote, block };
                (Yaml { span, kind, tagged: tag.is_some() }, anchor)
            }
            Event::Alias(id) => match anchors.get(&id) {
                Some(value) => (value.clone(), 0),
                None => return Err((span.start, "this alias has no anchor".into())),
            },
            Event::SequenceStart(anchor, tag) => {
                open.push((Yaml { span, kind: Kind::List(vec![]), tagged: tag.is_some() }, anchor, None));
                continue;
            }
            Event::MappingStart(anchor, tag) => {
                open.push((Yaml { span, kind: Kind::Map(vec![]), tagged: tag.is_some() }, anchor, None));
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let (mut value, anchor, _) = open.pop().expect("the parser closes only what it opened");
                value.span.end = span.end;
                (value, anchor)
            }
            _ => continue,
        };
        if anchor > 0 {
            anchors.insert(anchor, done.clone());
        }
        match open.last_mut() {
            None => return Ok(Some(done)),
            Some((Yaml { kind: Kind::List(items), .. }, ..)) => items.push(done),
            Some((Yaml { kind: Kind::Map(entries), .. }, _, key)) => match key.take() {
                Some(k) => entries.push((k, done)),
                None => *key = Some(done),
            },
            Some(_) => unreachable!("only lists and maps are opened"),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_where_values_are_written() {
        let text = "é: 'ü'\nnav:\n  - Home: index.md # first\n  - \"a b.md\"\nx: !ENV [A, b]\n";
        let y = parse(text).unwrap().unwrap();
        let nav = y.get("nav").unwrap().list();
        let home = nav[0].get("Home").unwrap();
        assert_eq!((&text[home.span.clone()], home.text()), ("index.md", Some("index.md")));
        assert_eq!((&text[nav[1].span.clone()], nav[1].text()), ("\"a b.md\"", Some("a b.md")));
        assert!(y.get("x").unwrap().tagged);
        assert_eq!(&text[y.get("é").unwrap().span.clone()], "'ü'");
    }

    #[test]
    fn says_where_a_mistake_is() {
        assert!(parse("a: [1").is_err());
        assert!(parse("").unwrap().is_none());
    }
}

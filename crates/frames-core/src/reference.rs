//! Places in a file that name another file: links, images, includes, and the entries of a map or a table of contents.
//!
//! Every format's reader finds its own and describes them the same way, so checking links and moving files is written
//! once for all of them.

use crate::paths::{self, percent_decode, percent_encode, split_address};
use crate::xml::escape_attribute;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Where a link leads.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A file on this computer, and what in it. The path is worked out in full.
    Place { file: PathBuf, anchor: Option<String> },
    /// A web address, or anything else Frames leaves to the browser.
    External(String),
    /// A link that leads nowhere, as it's written: a key nobody defines, or an id that isn't there.
    Broken(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Role {
    /// An entry of the project's tree.
    Tree,
    Link,
    Image,
    /// Another file's content, put in here.
    Include,
    /// The same, with something to show when the file isn't there.
    OptionalInclude,
    /// Some or all of a file's text as it is, such as an example of code.
    Text,
}

/// How a reference is written, which decides how a new one has to be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Written {
    /// An address in an XML attribute, between these quotes.
    XmlAddress(char),
    /// The file of an entity in a DTD, between these quotes.
    Entity(char),
    /// A Markdown link's address, `<between these>` or bare.
    Markdown { angle: bool },
    /// A value in YAML, without quotes or with these.
    Yaml(Option<char>),
    /// A whole TOML string, its quotes included.
    Toml,
    /// Somewhere in the span, but Frames can't tell where. It can be checked, not changed.
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reference {
    pub role: Role,
    /// What is written, with the format's own escapes worked out.
    pub value: String,
    /// The bytes that say it.
    pub span: Range<usize>,
    pub written: Written,
    /// The folder it's relative to, when that isn't the folder of the file it's in.
    pub base: Option<PathBuf>,
}

impl Reference {
    fn is_path(&self) -> bool {
        matches!(self.written, Written::Yaml(_) | Written::Toml)
    }

    /// The path, and what comes after it.
    fn parts(&self) -> (String, &str) {
        if self.is_path() {
            return (self.value.clone(), "");
        }
        let (path, _, _) = split_address(&self.value);
        (percent_decode(path), &self.value[path.len()..])
    }

    /// The file this names, when it's written in the given file. None for a web address, an address from the root of
    /// a website, and a link within the same file.
    pub fn file(&self, written_in: &Path) -> Option<PathBuf> {
        let (path, _) = self.parts();
        if path.is_empty() || path.starts_with(['/', '\\']) || paths::has_scheme(&self.value) {
            return None;
        }
        let folder = self.base.as_deref().unwrap_or(paths::folder(written_in));
        Some(paths::normalize(&folder.join(path)))
    }

    /// Where it leads. An empty path is the file itself.
    pub fn target(&self, written_in: &Path) -> Target {
        let (path, rest) = self.parts();
        let anchor = split_address(rest).2.strip_prefix('#').filter(|a| !a.is_empty()).map(percent_decode);
        match self.file(written_in) {
            Some(file) => Target::Place { file, anchor },
            None if path.is_empty() && !paths::has_scheme(&self.value) => {
                Target::Place { file: written_in.to_path_buf(), anchor }
            }
            None => Target::External(self.value.clone()),
        }
    }

    /// The text to put in place of the old one, so that this names `file` when it's written in a file in `folder`.
    pub fn rewritten(&self, folder: &Path, file: &Path) -> Option<String> {
        if self.written == Written::Unknown {
            return None;
        }
        let mut path = paths::relative(folder, file)?;
        let (old, rest) = self.parts();
        if old.starts_with("./") && !path.starts_with('.') {
            path.insert_str(0, "./");
        }
        if old.ends_with('/') {
            path.push('/');
        }
        if !self.is_path() {
            // a colon in the first part would make it look like a web address
            if path.split('/').next().is_some_and(|first| first.contains(':')) {
                path.insert_str(0, "./");
            }
            path = percent_encode(&path);
        }
        Some(match self.written {
            Written::XmlAddress(quote) => escape_attribute(&(path + rest), quote),
            Written::Entity(quote) => (path + rest).replace(quote, if quote == '"' { "%22" } else { "%27" }),
            Written::Markdown { angle: true } => path + rest,
            // An unmatched ( or ) would end the address early, so both are always escaped.
            Written::Markdown { angle: false } => path.replace('(', "%28").replace(')', "%29") + rest,
            Written::Yaml(quote) => yaml(&path, quote),
            Written::Unknown => return None,
            Written::Toml => format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\"")),
        })
    }
}

/// A path as a YAML value, with the quotes it already has, or added when it can't be written without.
fn yaml(path: &str, quote: Option<char>) -> String {
    match quote {
        Some('\'') => path.replace('\'', "''"),
        Some(_) => path.replace('\\', "\\\\").replace('"', "\\\""),
        None => {
            let odd = path.starts_with(|c: char| !c.is_alphanumeric() && !"./_".contains(c))
                || path.contains(": ")
                || path.contains(" #")
                || path.contains(['[', ']', '{', '}', ',', '"', '\''])
                || path.ends_with([' ', ':'])
                || path.trim() != path
                || path.parse::<f64>().is_ok();
            if odd { format!("'{}'", path.replace('\'', "''")) } else { path.to_string() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(value: &str, written: Written) -> Reference {
        Reference { role: Role::Link, value: value.into(), span: 0..0, written, base: None }
    }

    #[test]
    fn finds_the_file_and_the_place_in_it() {
        let r = |v: &str| reference(v, Written::Markdown { angle: false }).target(Path::new("/p/a/x.md"));
        let place = |f: &str, a: Option<&str>| Target::Place { file: f.into(), anchor: a.map(Into::into) };
        assert_eq!(r("../b%20c.md?q#%C3%A9"), place("/p/b c.md", Some("é")));
        assert_eq!(r("#here"), place("/p/a/x.md", Some("here")));
        assert_eq!(r("https://a.b/c.md"), Target::External("https://a.b/c.md".into()));
        assert_eq!(r("/abs.md"), Target::External("/abs.md".into()));
        let path = reference("a#b%20.png", Written::Toml);
        assert_eq!(path.target(Path::new("/p/x.toml")), place("/p/a#b%20.png", None));
    }

    #[test]
    fn rewriting_keeps_the_rest_and_escapes_for_the_format() {
        let w = |value: &str, written, file: &str| {
            reference(value, written).rewritten(Path::new("/p/a"), Path::new(file)).unwrap()
        };
        assert_eq!(w("x.md?q#frag", Written::Markdown { angle: false }, "/p/b (1).md"), "../b%20%281%29.md?q#frag");
        assert_eq!(w("./x.md", Written::Markdown { angle: false }, "/p/a/y.md"), "./y.md");
        assert_eq!(w("x.dita#t/e", Written::XmlAddress('"'), "/p/a/R&D \"q\".dita"), "R&amp;D%20%22q%22.dita#t/e");
        assert_eq!(w("x.png", Written::XmlAddress('\''), "/p/a/it's 1.png"), "it&apos;s%201.png");
        assert_eq!(w("x.md", Written::Yaml(None), "/p/a/a, b.md"), "'a, b.md'");
        assert_eq!(w("x.md", Written::Yaml(None), "/p/a/a b.md"), "a b.md");
        assert_eq!(w("x.md", Written::Toml, "/p/a/a\"b.md"), "\"a\\\"b.md\"");
    }
}

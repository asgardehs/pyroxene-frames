//! One module per format, and working out which one a project is in.

pub mod dita;
pub mod docbook;
pub mod markdown;
pub mod mkdocs;
pub mod plain;
pub mod schemas;
pub mod xmlfile;

use crate::files::Files;
use crate::paths::extension;
use crate::project::{Format, Result, error};
use crate::reference::{Reference, Target};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use xmlfile::Vocabulary;

pub const MARKDOWN: [&str; 5] = ["md", "markdown", "mdown", "mkdn", "mkd"];

pub fn is_markdown(path: &Path) -> bool {
    MARKDOWN.contains(&extension(path).as_str())
}

/// Which format a path is in, and the file that holds its tree (or, for Markdown without one, the folder).
pub fn detect(path: &Path, files: &Files) -> Result<(Format, PathBuf)> {
    if files.is_dir(path) {
        return detect_folder(path, files);
    }
    let source = match files.read(path) {
        Ok(s) => s,
        Err(e) => return error(format!("{}: {e}", path.display())),
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    if name == plain::FILE {
        return Ok((Format::Markdown, path.into()));
    }
    match extension(path).as_str() {
        "yml" | "yaml" => Ok((Format::MkDocs, path.into())),
        "ditamap" => Ok((Format::Dita, path.into())),
        _ => match xmlfile::vocabulary(path, &source.text) {
            Some(Vocabulary::DitaMap) => Ok((Format::Dita, path.into())),
            Some(Vocabulary::DocBook) => Ok((Format::DocBook, path.into())),
            Some(Vocabulary::DitaTopic) => {
                error(format!("{} is a single DITA topic. Open the map it belongs to.", path.display()))
            }
            None => error(format!(
                "{} isn't something Frames can open. It opens a DITA map, a DocBook book or article, an mkdocs.yml, a \
                 frames.toml, or a folder with one of those or with Markdown files in it.",
                path.display()
            )),
        },
    }
}

fn detect_folder(folder: &Path, files: &Files) -> Result<(Format, PathBuf)> {
    for (name, format) in [("mkdocs.yml", Format::MkDocs), ("mkdocs.yaml", Format::MkDocs), (plain::FILE, Format::Markdown)] {
        if files.is_file(&folder.join(name)) {
            return Ok((format, folder.join(name)));
        }
    }
    // A map or a book that another one includes isn't the project's root.
    let mut roots = vec![];
    let mut included: HashSet<PathBuf> = HashSet::new();
    for file in files.list_here(folder) {
        let Ok(source) = files.read(&file) else { continue };
        let format = match xmlfile::vocabulary(&file, &source.text) {
            Some(Vocabulary::DitaMap) => Format::Dita,
            Some(Vocabulary::DocBook) => Format::DocBook,
            _ => continue,
        };
        included.extend(xmlfile::references(&source).iter().filter_map(|r: &Reference| match r.target(&file) {
            Target::Place { file: to, .. } if to != file => Some(to),
            _ => None,
        }));
        if format == Format::Dita || docbook::is_document(&source.text) {
            roots.push((format, file));
        }
    }
    roots.retain(|(_, f)| !included.contains(f));
    match roots.len() {
        1 => Ok(roots.remove(0)),
        0 if files.list(folder, true).iter().any(|f| is_markdown(f)) => Ok((Format::Markdown, folder.into())),
        0 => error(format!("There's no documentation project in {}", folder.display())),
        _ => {
            let names: Vec<_> = roots.iter().map(|(_, f)| format!("  {}", f.display())).collect();
            error(format!("There's more than one project in this folder. Say which one to open:\n{}", names.join("\n")))
        }
    }
}

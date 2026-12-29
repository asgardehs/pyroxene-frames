//! Real projects, when there are some to try. Not part of an ordinary run:
//!
//! ```sh
//! FRAMES_CORPUS=~/some/projects cargo test --release --test corpus -- --ignored --nocapture
//! ```
//!
//! Nothing in the folder is changed.

use frames_core::files::Files;
use frames_core::xml::{self, Document, Kind, NodeId, TOP};
use frames_core::{paths, relocate};
use std::path::{Path, PathBuf};

fn corpus() -> PathBuf {
    std::env::var_os("FRAMES_CORPUS").expect("set FRAMES_CORPUS to a folder of projects").into()
}

fn rebuild(text: &str, doc: &Document, id: NodeId, out: &mut String) {
    let node = &doc.nodes[id];
    match &node.kind {
        Kind::Top => node.children.iter().for_each(|&c| rebuild(text, doc, c, out)),
        Kind::Element(e) => {
            out.push_str(&text[e.start_tag.clone()]);
            node.children.iter().for_each(|&c| rebuild(text, doc, c, out));
            out.push_str(&text[e.end_tag.clone().unwrap_or(0..0)]);
        }
        _ => out.push_str(&text[node.span.clone()]),
    }
}

/// Every XML file comes out of the parser as it went in, and another parser agrees on whether it's well-formed.
#[test]
#[ignore = "needs a folder of real projects"]
fn xml_files_lose_nothing() {
    let files = Files::new();
    let (mut read, mut compared) = (0, 0);
    for path in files.list(&corpus(), false) {
        if !["xml", "dita", "ditamap", "xsl", "svg", "rng", "xsd"].contains(&paths::extension(&path).as_str()) {
            continue;
        }
        let Ok(source) = files.read(&path) else { continue };
        let doc = xml::parse(&source.text);
        let mut out = String::new();
        rebuild(&source.text, &doc, TOP, &mut out);
        assert!(out == source.text, "{} came out different", path.display());
        read += 1;
        let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
        match roxmltree::Document::parse_with_options(&source.text, options) {
            Ok(_) => assert_eq!(doc.errors, [], "{}", path.display()),
            // it knows only the entities in the file itself, and no parameter entities (%name;)
            Err(roxmltree::Error::UnknownEntityReference(..)) => continue,
            Err(_) if doc.doctype().is_some_and(|d| d.subset.clone().is_some_and(|s| source.text[s].contains('%'))) => continue,
            Err(e) => assert_ne!(doc.errors, [], "{}: {e}", path.display()),
        }
        compared += 1;
    }
    println!("{read} files read, {compared} compared with roxmltree");
}

/// Any file and any folder can be renamed: planning it checks that every reference still leads where it did.
#[test]
#[ignore = "needs a folder of real projects"]
fn everything_can_be_moved() {
    let most = std::env::var("FRAMES_MOVES").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
    let projects = std::fs::read_dir(corpus()).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_dir());
    std::thread::scope(|s| projects.for_each(|p| drop(s.spawn(move || move_things(&p, most)))));
}

fn move_things(project: &Path, most: usize) {
    let all = Files::new().list(project, true);
    let mut moves: Vec<PathBuf> = all.iter().map(|f| paths::folder(f).to_path_buf()).collect();
    moves.dedup();
    moves.extend(all);
    moves.retain(|m| m != project);
    let step = moves.len().div_ceil(most).max(1);
    let moves: Vec<&PathBuf> = moves.iter().step_by(step).collect();
    // a few at a time, because the largest project takes far longer than the others
    std::thread::scope(|s| moves.chunks(moves.len().div_ceil(4)).for_each(|some| drop(s.spawn(|| move_some(project, some)))));
}

fn move_some(project: &Path, moves: &[&PathBuf]) {
    let (mut done, mut links, mut refused) = (0, 0, 0);
    for from in moves {
        let name = format!("new name (é & 'x'){}", from.extension().map(|e| format!(".{}", e.display())).unwrap_or_default());
        match relocate::plan(project, from, &project.join("else where").join(name)) {
            Ok(plan) => links += plan.changes.iter().map(|c| c.references).sum::<usize>(),
            Err(e) if e.0.contains("This is a bug") => panic!("{}: {e}", from.display()),
            Err(_) => refused += 1,
        }
        done += 1;
    }
    println!("{}: {done} moves tried, {links} links changed, {refused} refused", project.display());
}

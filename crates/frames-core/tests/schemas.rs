//! Asks others whether Frames reads schemas rightly. These need things that aren't in the repository, so they only run
//! when asked to:
//!
//! - `FRAMES_SPECTEST`: `mod/rng-validate/test/spectest.xml` from <https://github.com/relaxng/jing-trang>, the tests that
//!   James Clark wrote with RELAX NG.
//! - `FRAMES_JING`: a folder with Jing's jar and those it needs, such as `lib` in the DITA Open Toolkit. Needs Java.
//! - `FRAMES_CORPUS`: as for `corpus.rs`.

use frames_core::files::Files;
use frames_core::formats::schemas;
use frames_core::project::Problem;
use frames_core::relaxng::{Content, Item, Name, Schema, Tree, XML};
use frames_core::xml::{self, Document, Kind, NodeId, split_name};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A document without entities or included files.
struct Plain(Document);

impl Plain {
    fn named(&self, id: NodeId, name: &str, attribute: bool) -> Name {
        match split_name(name) {
            ("", local) if attribute => Name::new("", local),
            ("xml", local) => Name::new(XML, local),
            (prefix, local) => Name::new(self.0.namespace(id, prefix).unwrap_or(""), local),
        }
    }
}

impl Tree for Plain {
    type Element = NodeId;

    fn name(&self, &id: &NodeId) -> Name {
        self.named(id, self.0.nodes[id].name(), false)
    }

    fn same(&self, a: &NodeId, b: &NodeId) -> bool {
        a == b
    }

    fn attributes(&self, &id: &NodeId) -> Vec<(Name, String)> {
        let all = &self.0.element(id).unwrap().attributes;
        all.iter().filter(|a| !a.name.starts_with("xmlns")).map(|a| (self.named(id, &a.name, true), a.value.clone())).collect()
    }

    fn content(&mut self, &id: &NodeId) -> Content<NodeId> {
        let mut items: Vec<Item<NodeId>> = vec![];
        for &child in &self.0.nodes[id].children {
            match (&self.0.nodes[child].kind, items.last_mut()) {
                (Kind::Text(t) | Kind::CData(t), Some(Item::Text(before))) => before.push_str(t),
                (Kind::Text(t) | Kind::CData(t), _) => items.push(Item::Text(t.clone())),
                (Kind::Element(_), _) => items.push(Item::Element(child)),
                _ => {}
            }
        }
        Content { items, whole: true }
    }
}

/// The text of the one element in a part of the test suite, able to stand alone.
fn inside(suite: &Document, text: &str, id: NodeId) -> Option<String> {
    let child = *suite.nodes[id].children.iter().find(|&&c| suite.element(c).is_some())?;
    Some(text[suite.nodes[child].span.clone()].to_string())
}

#[test]
#[ignore = "needs the RELAX NG test suite"]
fn the_relax_ng_test_suite() {
    let text = std::fs::read_to_string(std::env::var("FRAMES_SPECTEST").expect("FRAMES_SPECTEST isn't set")).unwrap();
    let suite = xml::parse(&text);
    let named = |id: NodeId, name: &str| -> Vec<NodeId> {
        suite.nodes[id].children.iter().copied().filter(|&c| suite.nodes[c].name() == name).collect()
    };
    let (mut right, mut wrong, mut skipped) = (0, vec![], vec![]);
    for case in (0..suite.nodes.len()).filter(|&i| suite.nodes[i].name() == "testCase") {
        let Some(&correct) = named(case, "correct").first() else { continue };
        let line = text[..suite.nodes[case].span.start].lines().count() + 1;
        let mut resources: HashMap<String, String> = HashMap::new();
        for part in named(case, "resource") {
            let name = suite.attribute(part, "name").unwrap().value.clone();
            resources.insert(name, inside(&suite, &text, part).unwrap_or_default());
        }
        let mut folders: Vec<(String, NodeId)> = named(case, "dir").into_iter().map(|f| (String::new(), f)).collect();
        while let Some((path, folder)) = folders.pop() {
            let path = format!("{path}{}/", suite.attribute(folder, "name").unwrap().value);
            for part in named(folder, "resource") {
                let file = &suite.attribute(part, "name").unwrap().value;
                resources.insert(format!("{path}{file}"), inside(&suite, &text, part).unwrap_or_default());
            }
            folders.extend(named(folder, "dir").into_iter().map(|f| (path.clone(), f)));
        }
        resources.insert("schema.rng".into(), inside(&suite, &text, correct).unwrap());
        let mut schema = match Schema::read("schema.rng", &|p| resources.get(p).cloned()) {
            Ok(s) => s,
            Err(e) => {
                skipped.push(format!("{line}: {e}"));
                continue;
            }
        };
        for (kind, valid) in [("valid", true), ("invalid", false)] {
            for id in named(case, kind) {
                let document = inside(&suite, &text, id).unwrap();
                let mut tree = Plain(xml::parse(&document));
                if tree.0.nodes.iter().any(|n| matches!(n.kind, Kind::Entity(_))) {
                    continue; // declared at the top of the suite
                }
                let root = tree.0.root().unwrap();
                let findings = schema.check(&mut tree, &root);
                if findings.is_empty() == valid {
                    right += 1;
                } else {
                    wrong.push(format!("{line}: {document} should be {kind}: {findings:?}"));
                }
            }
        }
    }
    println!("{right} right, {} wrong, {} schemas not read", wrong.len(), skipped.len());
    println!("{}\n{}", wrong.join("\n"), skipped.join("\n"));
    assert!(wrong.is_empty());
}

/// The same numbers each time, so that a failure can be seen again.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// Damages a document in one of the ways people do.
fn damage(text: &str, random: &mut Random) -> String {
    let doc = xml::parse(text);
    let elements: Vec<NodeId> = (1..doc.nodes.len()).filter(|&i| doc.element(i).is_some() && doc.nodes[i].parent != 0).collect();
    if elements.is_empty() {
        return text.into();
    }
    let one = elements[random.below(elements.len())];
    let other = elements[random.below(elements.len())];
    let (span, start) = (doc.nodes[one].span.clone(), doc.element(one).unwrap().start_tag.clone());
    let there = doc.nodes[other].span.start;
    let copy = &text[span.clone()];
    let attributes = &doc.element(one).unwrap().attributes;
    let name_end = start.start + 1 + doc.nodes[one].name().len();
    match random.below(8) {
        0 => format!("{}{}", &text[..span.start], &text[span.end..]),
        1 => format!("{}{copy}{}", &text[..there], &text[there..]),
        2 => format!("{} strange=\"x\"{}", &text[..name_end], &text[name_end..]),
        3 if !attributes.is_empty() => {
            let value = &attributes[random.below(attributes.len())].value_span;
            format!("{}not right{}", &text[..value.start], &text[value.end..])
        }
        4 => format!("{}loose words{}", &text[..span.start], &text[span.start..]),
        5 => {
            // another element's name on this one
            let name = doc.nodes[other].name();
            let end = doc.element(one).unwrap().end_tag.clone();
            let close = end.map_or(String::new(), |_| format!("</{name}>"));
            let body = doc.element(one).unwrap().end_tag.as_ref().map_or(start.end, |e| e.start);
            format!("{}{name}{}{}{close}{}", &text[..start.start + 1], &text[name_end..start.end], &text[start.end..body], &text[span.end..])
        }
        6 => {
            // only its tags are taken away
            let body = doc.element(one).unwrap().end_tag.as_ref().map_or(start.end, |e| e.start);
            format!("{}{}{}", &text[..span.start], &text[start.end..body.max(start.end)], &text[span.end..])
        }
        _ if !attributes.is_empty() => {
            let a = &attributes[random.below(attributes.len())];
            let from = text[..a.value_span.start].rfind(a.name.as_str()).unwrap();
            format!("{}{}", &text[..from], &text[a.value_span.end + 1..])
        }
        _ => text.into(),
    }
}

/// Leaves out the document type, whose DTD Jing would look for, but keeps the lines.
fn without_doctype(text: &str) -> String {
    let doc = xml::parse(text);
    let doctype = doc.nodes.iter().find(|n| matches!(&n.kind, Kind::Doctype(d) if d.public_id.is_some() || d.system_id.is_some()));
    doctype.map_or(text.into(), |n| {
        let lines = "\n".repeat(text[n.span.clone()].matches('\n').count());
        format!("{}{lines}{}", &text[..n.span.start], &text[n.span.end..])
    })
}

#[test]
#[ignore = "needs Jing, Java and a folder of real projects"]
fn jing_agrees() {
    let jing = std::env::var("FRAMES_JING").expect("FRAMES_JING isn't set");
    let corpus = PathBuf::from(std::env::var("FRAMES_CORPUS").expect("FRAMES_CORPUS isn't set"));
    let copies: usize = std::env::var("FRAMES_COPIES").ok().and_then(|n| n.parse().ok()).unwrap_or(4);
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples");
    let mut by_schema: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    let files = Files::new();
    for path in files.list(&corpus, false).into_iter().chain(files.list(&samples, false)) {
        let extension = path.extension().unwrap_or_default();
        if extension != "dita" && extension != "ditamap" && extension != "xml" {
            continue;
        }
        let Ok(source) = files.read(&path) else { continue };
        let Some(schema) = schemas::schema_of(&path, &files) else { continue };
        let text = without_doctype(&source.text);
        // entities and included files are Frames's own work to put in place, which Jing doesn't do
        let doc = xml::parse(&text);
        if doc.errors.is_empty() && !text.contains("XInclude") && !doc.nodes.iter().any(|n| matches!(n.kind, Kind::Entity(_))) {
            by_schema.entry(schema).or_default().push(text);
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let results: Vec<(usize, usize, Vec<String>)> = std::thread::scope(|scope| {
        let jobs: Vec<_> = by_schema.iter().map(|(schema, texts)| {
            let (jing, dir) = (&jing, dir.path().join(schema.replace('/', "-")));
            scope.spawn(move || compare(jing, &dir, schema, texts, copies))
        }).collect();
        jobs.into_iter().map(|j| j.join().unwrap()).collect()
    });
    let mut wrong = vec![];
    for ((schema, texts), (valid, invalid, different)) in by_schema.iter().zip(results) {
        println!("{schema}: {} files, {valid} right and {invalid} wrong by both, {} different", texts.len(), different.len());
        wrong.extend(different);
    }
    println!("{}", wrong.iter().take(20).cloned().collect::<Vec<_>>().join("\n\n"));
    assert!(wrong.is_empty());
}

/// Has Frames and Jing check the same files. Gives how many both allowed, how many neither did, and the differences.
fn compare(jing: &str, dir: &Path, schema: &'static str, texts: &[String], copies: usize) -> (usize, usize, Vec<String>) {
    std::fs::create_dir_all(dir).unwrap();
    let mut random = Random(texts.len() as u64);
    let mut paths = vec![];
    for (i, text) in texts.iter().enumerate() {
        for n in 0..=copies {
            let text = if n == 0 { text.clone() } else { damage(text, &mut random) };
            if !xml::parse(&text).errors.is_empty() {
                continue;
            }
            let path = dir.join(format!("{i}-{n}.xml"));
            std::fs::write(&path, text).unwrap();
            paths.push(path);
        }
    }
    let list = dir.join("files.txt");
    let schema_file = Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas").join(schema);
    let quoted = |text: String| format!("\"{}\"", text.replace('\\', "\\\\"));
    // -i: whether ids are there and used once is checked by Frames for every format in the same way
    let mut arguments: Vec<String> = ["-Xmx1g", "-cp"].map(String::from).into();
    arguments.push(quoted(format!("{jing}/*")));
    arguments.extend(["com.thaiopensource.relaxng.util.Driver", "-i"].map(String::from));
    arguments.push(quoted(schema_file.display().to_string()));
    arguments.extend(paths.iter().map(|p| quoted(p.display().to_string())));
    std::fs::write(&list, arguments.join("\n")).unwrap();
    let output = Command::new("java").arg(format!("@{}", list.display())).output().expect("Java can be run");
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    let mut errors: HashMap<PathBuf, String> = HashMap::new();
    for line in said.lines() {
        let Some(at) = line.find(".xml:") else { panic!("Jing said: {line}") };
        errors.entry(PathBuf::from(&line[..at + 4])).or_insert(line[at + 5..].into());
    }
    let files = Files::new();
    let (mut valid, mut invalid, mut different) = (0, 0, vec![]);
    for path in paths {
        let ours: Vec<Problem> = schemas::check_file(&path, schema, &files);
        match (errors.get(&path), ours.first()) {
            (None, None) => valid += 1,
            (Some(_), Some(_)) => invalid += 1,
            (jing, ours) => {
                let kept = std::env::temp_dir().join(format!("frames-{}-{}", schema.replace('/', "-"), path.file_name().unwrap().display()));
                std::fs::copy(&path, &kept).unwrap();
                different.push(format!("{}\n  Jing: {jing:?}\n  Frames: {ours:?}", kept.display()));
            }
        }
    }
    (valid, invalid, different)
}

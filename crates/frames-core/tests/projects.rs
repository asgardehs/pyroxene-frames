//! The sample projects, which are the same small manual in each format: opened, checked, published and changed.

use frames_core::files::Files;
use frames_core::project::{Node, NodeTo, Project, Severity};
use frames_core::{relocate, site};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const FORMATS: [&str; 4] = ["dita", "docbook", "mkdocs", "markdown"];

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let to = to.join(entry.file_name());
        if entry.path().is_dir() { copy(&entry.path(), &to) } else { std::fs::copy(entry.path(), to).map(|_| ()).unwrap() }
    }
}

/// A copy of a sample, to change.
fn sample(format: &str) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().canonicalize().unwrap().join(format);
    copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples").join(format), &project);
    (dir, project)
}

fn write(folder: &Path, name: &str, text: &str) {
    let path = folder.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn open(path: &Path) -> Project {
    Project::open(path, &Files::new()).unwrap()
}

fn titles(nodes: &[Node]) -> Vec<String> {
    nodes.iter().flat_map(|n| {
        let own = matches!(n.to, NodeTo::Page(_, None) | NodeTo::Heading).then(|| n.title.clone());
        own.into_iter().chain(titles(&n.children))
    }).collect()
}

fn errors(project: &Project) -> Vec<String> {
    let wrong = project.problems.iter().filter(|p| p.severity != Severity::NotYet);
    wrong.map(|p| format!("{}: {}", p.file.file_name().unwrap().display(), p.message)).collect()
}

fn contents(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let files = Files::new().list(folder, false);
    files.into_iter().map(|f| (f.strip_prefix(folder).unwrap().to_path_buf(), std::fs::read(&f).unwrap())).collect()
}

#[test]
fn every_format_gives_the_same_tree() {
    for format in FORMATS {
        let (_dir, folder) = sample(format);
        let project = open(&folder);
        assert_eq!(project.title, "Watering guide", "{format}");
        let first = if matches!(format, "dita" | "docbook") { "How the Drip 200 works" } else { "Overview" };
        let expected = [first, "Setting up", "Fitting the pump", "Setting the timer"];
        assert_eq!(titles(&project.tree), expected, "{format}");
        assert_eq!(project.problems, [], "{format}");
    }
}

#[test]
fn every_format_publishes_the_same_manual() {
    for format in FORMATS {
        let (dir, folder) = sample(format);
        let (before, out) = (contents(&folder), dir.path().join("out"));
        site::build(&open(&folder), &Files::new(), &out).unwrap();
        let pages: Vec<String> = contents(&out).into_iter().filter(|(p, _)| p.extension().is_some_and(|e| e == "html"))
            .map(|(_, b)| String::from_utf8(b).unwrap()).collect();
        for text in ["Fill the tank to the line.", "Tomatoes", "system.svg\" alt=\"A tank, a pump and a tray of plants\"", "class=\"note warning\""] {
            assert!(pages.iter().any(|p| p.contains(text)), "{format} has no {text}");
        }
        assert!(!pages.iter().any(|p| p.contains("class=\"broken\"")), "{format}");
        assert!(contents(&out).keys().any(|p| p.ends_with("images/system.svg")), "{format}");
        assert_eq!(contents(&folder), before, "publishing changed the {format} project");
    }
}

#[test]
fn renaming_changes_the_links_and_not_one_other_byte() {
    for (format, from, to, changed) in [
        ("dita", "tasks/set-timer.dita", "tasks/the timer.dita", vec!["concepts/overview.dita", "guide.ditamap", "tasks/fit-pump.dita"]),
        ("docbook", "set-timer.xml", "parts/the timer.xml", vec!["guide.xml"]),
        ("mkdocs", "docs/setup/set-timer.md", "docs/setup/the timer.md", vec!["docs/index.md", "docs/setup/fit-pump.md", "mkdocs.yml"]),
        ("markdown", "setup/set-timer.md", "setup/the timer.md", vec!["frames.toml", "index.md", "setup/fit-pump.md"]),
    ] {
        let (_dir, folder) = sample(format);
        let before = contents(&folder);
        let tree = titles(&open(&folder).tree);
        let plan = relocate::plan(&folder, &folder.join(from), &folder.join(to)).unwrap();
        assert_eq!(contents(&folder), before, "a plan changes nothing");
        assert_eq!(plan.leftovers, [], "{format}");
        plan.carry_out().unwrap();

        let after = contents(&folder);
        assert_eq!(after[Path::new(to)], before[Path::new(from)], "{format}: the file itself");
        let mut different: Vec<_> = after.iter().filter(|(p, b)| before.get(*p).is_some_and(|old| old != *b)).map(|(p, _)| p.to_str().unwrap().replace('\\', "/")).collect();
        different.sort();
        assert_eq!(different, changed, "{format}");
        // Taking the new name out again gives the old text back, so nothing else changed.
        let (old, new) = (Path::new(from).file_name().unwrap().to_str().unwrap(), Path::new(to).file_name().unwrap().to_str().unwrap());
        for name in changed {
            let text = String::from_utf8(after[Path::new(name)].clone()).unwrap();
            let back = text.replace("parts/", "").replace(&new.replace(' ', "%20"), old).replace(new, old);
            assert_eq!(back.as_bytes(), before[Path::new(name)], "{format}: {name}");
        }
        let project = open(&folder);
        assert_eq!((project.problems.len(), titles(&project.tree)), (0, tree), "{format}");
    }
}

#[test]
fn moving_a_folder_keeps_links_right_both_ways() {
    for (format, from, to) in [
        ("dita", "tasks", "how-to/steps"), ("dita", "images", "pictures"), ("docbook", "images", "a/b"),
        ("mkdocs", "docs/setup", "docs/first/steps"), ("mkdocs", "docs/images", "docs/setup/images"), ("markdown", "setup", "steps"),
    ] {
        let (_dir, folder) = sample(format);
        let before = titles(&open(&folder).tree);
        let plan = relocate::plan(&folder, &folder.join(from), &folder.join(to)).unwrap();
        assert!(!plan.changes.is_empty(), "{format} {from}");
        plan.carry_out().unwrap();
        let project = open(&folder);
        assert_eq!((project.problems.len(), titles(&project.tree)), (0, before), "{format}: {from}: {:?}", project.problems);
    }
}

#[test]
fn line_ends_marks_and_comments_stay() {
    let (_dir, folder) = sample("markdown");
    write(&folder, "extra.md", "\u{FEFF}# Extra\r\n\r\nSee [it](setup/set-timer.md).  \r\n\r\n<!-- setup/set-timer.md -->\r\n");
    let plan = relocate::plan(&folder, &folder.join("setup/set-timer.md"), &folder.join("setup/t.md")).unwrap();
    // the comment isn't a link, so it's left for a person to look at
    let left: Vec<_> = plan.leftovers.iter().map(|l| (l.place, l.message.as_str())).collect();
    assert_eq!(left, [(Some((5, 12)), "This still says set-timer.md")]);
    plan.carry_out().unwrap();
    let text = std::fs::read_to_string(folder.join("extra.md")).unwrap();
    assert_eq!(text, "\u{FEFF}# Extra\r\n\r\nSee [it](setup/t.md).  \r\n\r\n<!-- setup/set-timer.md -->\r\n");
}

#[test]
fn a_move_never_replaces_anything() {
    let (_dir, folder) = sample("markdown");
    let before = contents(&folder);
    let plan = |from: &str, to: &str| relocate::plan(&folder, &folder.join(from), &folder.join(to)).err().map(|e| e.0);
    assert!(plan("index.md", "setup/fit-pump.md").unwrap().contains("exists already"));
    assert!(plan("setup", "setup/inside").unwrap().contains("into itself"));
    assert!(plan("gone.md", "a.md").unwrap().contains("doesn't exist"));
    assert!(plan("index.md", "../out.md").unwrap().contains("isn't inside"));
    assert!(plan("index.md", "index.txt").unwrap().contains("same kind"));
    // something that turns up after the plan was made
    let late = relocate::plan(&folder, &folder.join("index.md"), &folder.join("start.md")).unwrap();
    write(&folder, "start.md", "mine");
    assert!(late.carry_out().is_err());
    std::fs::remove_file(folder.join("start.md")).unwrap();
    assert_eq!(contents(&folder), before, "what was changed is put back");
}

#[test]
fn mkdocs_and_its_pages_move_together() {
    let (_dir, folder) = sample("mkdocs");
    let plan = |from: &str, to: &str| relocate::plan(&folder, &folder.join(from), &folder.join(to)).err().map(|e| e.0);
    assert!(plan("docs", "pages").unwrap().contains("can't move without the other"));
    assert!(plan("mkdocs.yml", "sub/mkdocs.yml").unwrap().contains("can't move without the other"));
}

#[test]
fn problems_say_where_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    write(d, "index.md", "# One\n\n[a](gone.md) [b](two.md#no) [c](two.md#two) ![d](no.png) [e](https://example.com/x.md) [f](#one)\n");
    write(d, "two.md", "# Two\n");
    assert_eq!(errors(&open(d)), ["index.md: gone.md doesn't exist", "index.md: There's no #no in two.md", "index.md: The image no.png doesn't exist"]);
    assert_eq!(open(d).problems[0].place, Some((3, 5)));
}

#[test]
fn dita_keys_and_conrefs() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    write(d, "m.ditamap", "<map><title>M</title><mapref href='sub/s.ditamap'/><topicref href='a.dita'/>\
        <keydef keys='name'><topicmeta><keywords><keyword>Outer</keyword></keywords></topicmeta></keydef></map>");
    write(d, "sub/s.ditamap", "<map><topicref href='b.dita' keys='b'/><keydef keys='name'><topicmeta><keywords><keyword>Inner</keyword></keywords></topicmeta></keydef></map>");
    write(d, "a.dita", "<topic id='a'><title>A <ph keyref='name'/></title><body><p conref='sub/b.dita#b/p'/><p><xref keyref='b'/> <xref keyref='nope'/></p>\
        <p id='loop' conref='#a/loop'/></body></topic>");
    write(d, "sub/b.dita", "<topic id='b'><title>B</title><body><p id='p'>Shared <xref href='../a.dita'/></p><p id='p'/></body></topic>");
    let project = open(d);
    // the outer map's definition counts, though the inner map comes first
    assert_eq!(titles(&project.tree), ["B", "A Outer"]);
    assert_eq!(errors(&project), [
        "a.dita: No map defines the key nope",
        "a.dita: This conref puts an element inside itself",
        "b.dita: Two elements in this topic have the id p",
    ]);
    let out = d.join("out");
    site::build(&project, &Files::new(), &out).unwrap();
    let html = std::fs::read_to_string(out.join("a.html")).unwrap();
    // a link that came in from another folder still leads to the same place
    assert!(html.contains("Shared <a href=\"a.html\">A Outer</a>"), "{html}");
    assert!(html.contains("<a href=\"sub/b.html\">B</a>"));
}

#[test]
fn docbook_reference_pages_have_their_own_titles() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.xml", "<book><title>B</title><reference><title>R</title>\
        <refentry><refmeta><refentrytitle>one</refentrytitle></refmeta><refnamediv><refname>no</refname></refnamediv></refentry>\
        <refentry><refnamediv><refname>two</refname><refname>also</refname></refnamediv></refentry>\
        <refentry><refmeta><fieldsynopsis><type>t</type><varname>three</varname></fieldsynopsis></refmeta><refnamediv/></refentry>\
        <refentry/></reference></book>");
    let project = open(dir.path());
    assert_eq!(titles(&project.tree), ["R", "one", "two", "three", "Refentry"]);
    assert_eq!(errors(&project), ["a.xml: This refentry has no title"]);
}

#[test]
fn xml_that_goes_too_deep_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let (open_tags, close_tags) = ("<section>".repeat(50_000), "</section>".repeat(50_000));
    write(dir.path(), "a.xml", &format!("<article>{open_tags}{close_tags}</article>"));
    let message = Project::open(&dir.path().join("a.xml"), &Files::new()).err().unwrap().0;
    assert!(message.contains("can't be read"), "{message}");
}

#[test]
fn a_website_only_goes_where_it_can_do_no_harm() {
    let (dir, folder) = sample("markdown");
    let (project, files) = (open(&folder), Files::new());
    let out = dir.path().join("out");
    write(&out, "mine.txt", "mine");
    assert!(site::build(&project, &files, &out).err().unwrap().0.contains("didn't make"));
    assert!(site::build(&project, &files, dir.path()).is_err());
    std::fs::remove_file(out.join("mine.txt")).unwrap();
    site::build(&project, &files, &out).unwrap();
    // built again: what's no longer in the project goes, and a file someone added stays
    write(&out, "mine.txt", "mine");
    std::fs::remove_file(folder.join("setup/fit-pump.md")).unwrap();
    site::build(&open(&folder), &files, &out).unwrap();
    assert!(!out.join("setup/fit-pump.html").exists() && out.join("setup/set-timer.html").exists());
    assert_eq!(std::fs::read_to_string(out.join("mine.txt")).unwrap(), "mine");
}

#[test]
fn unsaved_text_counts_instead_of_the_file() {
    let (_dir, folder) = sample("markdown");
    let mut files = Files::new();
    files.set_text(folder.join("index.md"), "[x](gone.md)".into());
    assert_eq!(errors(&Project::open(&folder, &files).unwrap()), ["index.md: gone.md doesn't exist"]);
    assert_eq!(open(&folder).problems, []);
}

#[test]
fn a_folder_with_two_projects_asks_which() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.ditamap", "<map><mapref href='c.ditamap'/></map>");
    write(dir.path(), "c.ditamap", "<map/>");
    assert_eq!(open(dir.path()).root.unwrap().file_name().unwrap(), "a.ditamap");
    write(dir.path(), "b.ditamap", "<map/>");
    let message = Project::open(dir.path(), &Files::new()).err().unwrap().0;
    assert!(message.contains("a.ditamap") && message.contains("b.ditamap") && !message.contains("c.ditamap"));
}

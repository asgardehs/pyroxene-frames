//! Documents that don't follow their schema, and what Frames says about them.

use frames_core::files::Files;
use frames_core::formats::schemas::{Allowed, allowed_at};
use frames_core::project::{Project, Severity};
use std::path::PathBuf;
use tempfile::TempDir;

/// The DITA problems of a topic with this in its body, with their places.
fn topic(body: &str) -> Vec<String> {
    dita("topic", "<!DOCTYPE topic PUBLIC \"-//OASIS//DTD DITA Topic//EN\" \"topic.dtd\">", &format!("<title>T</title>\n<body>{body}</body>"))
}

fn dita(root: &str, doctype: &str, inside: &str) -> Vec<String> {
    let dir = project(&[("m.ditamap", "<map><topicref href='a.dita'/></map>"), ("a.dita", &format!("{doctype}\n<{root} id='a'>{inside}</{root}>"))]);
    problems(&dir, "")
}

/// The problems of a DocBook article with this in it.
fn article(inside: &str) -> Vec<String> {
    let text = format!("<article xmlns='http://docbook.org/ns/docbook' version='5.1'><title>T</title>\n{inside}</article>");
    let dir = project(&[("a.xml", &text)]);
    problems(&dir, "a.xml")
}

fn project(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

fn problems(dir: &TempDir, root: &str) -> Vec<String> {
    let project = Project::open(&dir.path().join(root), &Files::new()).unwrap();
    project.problems.iter().map(|p| {
        let (line, column) = p.place.unwrap_or_default();
        let not_yet = if p.severity == Severity::NotYet { "not supported: " } else { "" };
        format!("{line}:{column} {not_yet}{}", p.message)
    }).collect()
}

#[test]
fn elements_in_the_wrong_place() {
    assert_eq!(topic("<p>Fine</p>"), [""; 0]);
    assert_eq!(topic("<para>x</para>"), ["3:7 There's no element <para> in this kind of document"]);
    assert_eq!(topic("<ul><p>x</p><li/></ul>"), ["3:11 <p> isn't allowed here in <ul>. What can go here: <data>, <data-about>, <li> or <sort-as>"]);
    // what's inside something misplaced is still checked
    assert_eq!(topic("<ul><li/><p>x<li/></p></ul>"), [
        "3:16 <p> isn't allowed here in <ul>. What can go here: <li>",
        "3:20 <li> isn't allowed here in <p>",
        "3:20 not supported: Frames doesn't know <li>, so its text is shown without any style",
    ]);
    assert_eq!(topic("loose"), ["3:1 Text isn't allowed directly in <body>"]);
    assert_eq!(topic("a<p/>b<p/>c"), ["3:1 Text isn't allowed directly in <body>"]);
}

#[test]
fn elements_that_are_missing() {
    assert_eq!(topic("<ul/>"), ["3:7 <ul> isn't finished: it still needs <li>"]);
    let dl = "3:15 <dlentry> isn't finished: it still needs <dd> and <dt>";
    assert_eq!(topic("<dl> <dlentry/></dl>").len(), 1);
    assert_eq!(topic("<dl>    <dlentry/></dl>"), [dl]);
    assert_eq!(dita("concept", "", "\n<conbody/>"), ["3:1 <title> is missing before <conbody>"]);
    // a general task can have sections, and a strict one can't
    let steps = "<title>T</title>\n<taskbody><section/><context/></taskbody>";
    let general = "<!DOCTYPE task PUBLIC \"-//OASIS//DTD DITA 1.2 General Task//EN\" \"x\">";
    assert_eq!(dita("task", general, steps), [""; 0]);
    assert_eq!(dita("task", "", steps).len(), 1);
}

#[test]
fn attributes() {
    assert_eq!(topic("<p size='1'>x</p>"), ["3:10 <p> can't have the attribute size"]);
    assert!(topic("<note\n type='loud'/>")[0].starts_with("4:2 type can't be “loud”. It can be: -dita-use-conref-target, attention, "));
    assert_eq!(dita("topic", "", "<title>T</title><body><image alt='x'/></body>"), [""; 0]);
    assert_eq!(dita("topic", "", "<title>T</title><body><table><tgroup><tbody><row/></tbody></tgroup></table></body>")[0],
        "2:44 <tgroup> needs the attribute cols");
    assert_eq!(topic("<image placement='middle' href='https://example.com/a.png'/>"), [
        "3:14 placement can't be “middle”. It can be: -dita-use-conref-target, break or inline",
    ]);
    let image = |attributes: &str| article(&format!("<mediaobject><imageobject><imagedata {attributes}/></imageobject></mediaobject>"));
    assert_eq!(image("fileref='a.png' depht='2'").iter().filter(|p| p.ends_with("<imagedata> can't have the attribute depht")).count(), 1);
    // without a file, it needs a drawing, which can be in any vocabulary
    assert!(image("width='1'").iter().any(|p| p == "2:27 <imagedata> isn't finished: something it needs is missing"));
}

#[test]
fn a_file_that_isnt_well_formed_waits() {
    assert_eq!(topic("<ul><p></ul>").iter().filter(|p| p.contains("allowed")).count(), 0);
}

#[test]
fn what_has_no_schema_here_is_said() {
    let light = "<!DOCTYPE topic PUBLIC \"-//OASIS//DTD LIGHTWEIGHT DITA Topic//EN\" \"x\">";
    let message = "isn't one of DITA 1.3's document types, so its files aren't checked against a schema";
    assert_eq!(dita("topic", light, "<title/><own/>"), [format!("2:1 not supported: -//OASIS//DTD LIGHTWEIGHT DITA Topic//EN {message}")]);
    // a file of the project's own, although it's called the same as a standard one
    let dir = project(&[
        ("m.ditamap", "<map><topicref href='a.dita'/></map>"),
        ("a.dita", "<!DOCTYPE topic SYSTEM 'topic.dtd'>\n<topic id='a'><title/><own/></topic>"),
        ("topic.dtd", ""),
    ]);
    assert_eq!(problems(&dir, ""), [format!("2:1 not supported: topic.dtd {message}")]);

    let dir = project(&[("a.xml", "<article><title>T</title><own/></article>")]);
    assert!(problems(&dir, "a.xml").contains(&"1:1 not supported: DocBook 4 isn't checked against its schema, only DocBook 5".into()));
    let own = "<?xml-model href='http://example.com/ours.rng'?><article xmlns='http://docbook.org/ns/docbook' version='5.1'><title/><own/></article>";
    let dir = project(&[("a.xml", own)]);
    assert!(problems(&dir, "a.xml").iter().any(|p| p.contains("has a schema of its own, http://example.com/ours.rng")));
}

#[test]
fn entities_and_included_files_are_checked_where_they_stand() {
    let dir = project(&[
        ("b.xml", "<!DOCTYPE book [<!ENTITY em '<emphasis>so</emphasis>'><!ENTITY bad '<title>so</title>'><!ENTITY part SYSTEM 'part.xml'>]>\n\
            <book xmlns='http://docbook.org/ns/docbook' xmlns:xi='http://www.w3.org/2001/XInclude' version='5.0'><title>T</title>\n\
            <chapter><title>C</title><para>Really &em;</para>\n<para>&bad;</para>\n&part;</chapter>\n<xi:include href='c.xml'/>\n\
            <chapter><title>D</title><xi:include href='gone.xml'/></chapter></book>"),
        ("part.xml", "<para>x</para>\n<nope/>"),
        ("c.xml", "<chapter xmlns='http://docbook.org/ns/docbook'>\n<para/></chapter>"),
    ]);
    assert_eq!(problems(&dir, "b.xml"), [
        "1:1 not supported: Frames doesn't know <title>, so its text is shown without any style",
        // the text of an entity has no place of its own, so it's the element it's used in
        "4:1 <title> isn't allowed here in <para>",
        // the chapter that includes it may not be unfinished, so that isn't said
        "7:44 gone.xml doesn't exist",
        "2:1 <info> or <title> is missing before <para>",
        "2:1 There's no element <nope> in this kind of document",
    ]);
}

#[test]
fn docbooks_own_rules() {
    let dir = project(&[("a.xml", "<article xmlns='http://docbook.org/ns/docbook'><title>T</title><para/></article>")]);
    assert_eq!(problems(&dir, "a.xml"), ["1:1 <article> needs the attribute version, because it's the outermost element"]);
    assert_eq!(article("<note><para>a</para>\n<tip><para>b</para></tip></note>"), ["3:1 <tip> isn't allowed anywhere inside <note>"]);
    assert_eq!(article("<para xml:id='p'><firstterm linkend='p'>t</firstterm></para>"), [
        "2:18 linkend on <firstterm> has to lead to a <glossentry>, and p is a <para>",
    ]);
}

/// The names of what can go at the `|` in a file.
fn allowed(name: &str, text: &str) -> (Vec<String>, bool) {
    let at = text.find('|').unwrap();
    let mut files = Files::new();
    let path = PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" }).join(name);
    files.set_text(path.clone(), text.replace('|', ""));
    match allowed_at(&path, at, &files) {
        Some(Allowed::Content { elements, text }) => (elements.iter().map(|c| c.name.local.to_string()).collect(), text),
        Some(Allowed::Attributes(all)) => {
            let shown = |a: &frames_core::relaxng::AttributeChoice| {
                format!("{}{}{}", a.name.local, if a.required { "!" } else { "" }, a.values.iter().map(|v| format!(" {v}")).collect::<String>())
            };
            (all.iter().map(shown).collect(), false)
        }
        None => (vec!["nothing".into()], false),
    }
}

#[test]
fn what_can_go_here() {
    let names = |text: &str| allowed("a.dita", text).0;
    assert_eq!(names("<topic id='a'>|</topic>"), ["title"]);
    assert_eq!(names("<topic id='a'><title/>|<body/></topic>"), ["abstract", "prolog", "shortdesc", "titlealts"]);
    // a second title or body wouldn't fit
    assert!(!names("<topic id='a'><title/><body/>|</topic>").contains(&"body".to_string()));
    assert_eq!(names("<topic id='a'><title/><body><ul>|</ul></body></topic>"), ["data", "data-about", "li", "sort-as"]);
    let (inside, text) = allowed("a.dita", "<topic id='a'><title/><body><p>a |</p></body></topic>");
    assert!(text && ["b", "xref", "uicontrol"].iter().all(|n| inside.iter().any(|i| i == n)) && !inside.contains(&"p".to_string()));
    // half typed: no end tags yet
    assert_eq!(names("<topic id='a'><title>T</title><body><ol>|"), ["data", "data-about", "li", "sort-as"]);
    assert_eq!(names("|<topic id='a'/>"), ["nothing"]);
    // in a task, the order counts
    let after_steps = names("<task id='a'><title/><taskbody><context/><steps><step><cmd/></step></steps>|</taskbody></task>");
    assert!(after_steps.contains(&"result".to_string()) && !after_steps.contains(&"context".to_string()), "{after_steps:?}");
}

#[test]
fn which_attributes_can_go_here() {
    let all = allowed("a.dita", "<topic id='a'><title/><body><note id='n' |/></body></topic>").0;
    assert!(all.iter().any(|a| a.starts_with("type ") && a.contains(" warning")) && !all.iter().any(|a| a == "id"), "{all:?}");
    assert!(allowed("a.dita", "<topic |><title/></topic>").0.contains(&"id!".to_string()));
}

#[test]
fn docbook_says_what_elements_are_for() {
    let text = "<article xmlns='http://docbook.org/ns/docbook' version='5.2'><title/><itemizedlist></itemizedlist></article>";
    let mut files = Files::new();
    let path = PathBuf::from(if cfg!(windows) { "C:\\a.xml" } else { "/a.xml" });
    files.set_text(path.clone(), text.into());
    let Some(Allowed::Content { elements, .. }) = allowed_at(&path, text.find("</item").unwrap(), &files) else { panic!() };
    let listitem = elements.iter().find(|c| &*c.name.local == "listitem").unwrap();
    assert!(listitem.about.as_ref().is_some_and(|a| a.contains("list")), "{listitem:?}");
}

//! The open project, on a thread of its own.
//!
//! `frames-core` shares what it read between its parts with `Rc`, which has to stay on one thread. That suits the window:
//! every request waits its turn, so a change is always made before the check that was asked for after it, and a slow check
//! never holds up the window.

use frames_core::completion::{self, OfferKind};
use frames_core::editor::{Change, Text};
use frames_core::files::Files;
use frames_core::project::{Node, NodeTo, Project, Severity};
use frames_core::site;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;

type Job = Box<dyn FnOnce(&mut Engine) + Send>;

/// What the rest of the program holds of the engine.
#[derive(Clone)]
pub struct Handle {
    jobs: Sender<Job>,
    unsaved: Arc<AtomicUsize>,
}

impl Handle {
    pub fn start() -> Handle {
        let unsaved = Arc::new(AtomicUsize::new(0));
        let (jobs, waiting): (_, Receiver<Job>) = channel();
        let count = unsaved.clone();
        std::thread::Builder::new()
            .name("engine".into())
            // files can be nested deeply
            .stack_size(16 << 20)
            .spawn(move || {
                let mut engine = Engine::default();
                for job in waiting {
                    // What's typed is in the engine, so one job that fails mustn't take the rest with it.
                    let _ = catch_unwind(AssertUnwindSafe(|| job(&mut engine)));
                    count.store(engine.open.values().filter(|o| o.text.is_changed()).count(), Ordering::Release);
                }
            })
            .expect("the engine's thread can start");
        Handle { jobs, unsaved }
    }

    /// Has the engine do something, and calls back with the result, or with None if it failed.
    pub fn send<T: 'static>(&self, work: impl FnOnce(&mut Engine) -> T + Send + 'static, done: impl FnOnce(Option<T>) + Send + 'static) {
        let job = Box::new(move |engine: &mut Engine| match catch_unwind(AssertUnwindSafe(|| work(engine))) {
            Ok(result) => done(Some(result)),
            Err(_) => done(None),
        });
        // the thread only ends with the program
        let _ = self.jobs.send(job);
    }

    /// The same, for a command of the window.
    pub async fn ask<T: Send + 'static>(&self, work: impl FnOnce(&mut Engine) -> Result<T, String> + Send + 'static) -> Result<T, String> {
        let (answer, mut answers) = tauri::async_runtime::channel(1);
        self.send(work, move |result| {
            let _ = answer.try_send(result);
        });
        let failed = "Something went wrong inside Frames. What you typed is still there; save it, and please report this.";
        answers.recv().await.flatten().unwrap_or_else(|| Err(failed.into()))
    }

    /// How many files have changes that aren't saved.
    pub fn unsaved(&self) -> usize {
        self.unsaved.load(Ordering::Acquire)
    }
}

#[derive(Default)]
pub struct Engine {
    /// What was opened: a folder, or the file that holds the tree.
    path: PathBuf,
    project: Option<Project>,
    /// The disk, with the texts of the open files over it.
    files: Files,
    open: HashMap<PathBuf, Open>,
    /// The images and other files that the previews so far can show, by the name they use for them.
    shown: BTreeMap<String, PathBuf>,
}

struct Open {
    text: Text,
    /// How many times it was changed.
    version: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    title: String,
    format: String,
    folder: PathBuf,
    /// The file that holds the tree.
    root: Option<PathBuf>,
    tree: Vec<Entry>,
    pages: Vec<PageView>,
    problems: Vec<ProblemView>,
    /// The versions of the open files that this is about.
    versions: HashMap<PathBuf, u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    title: String,
    kind: &'static str,
    file: Option<PathBuf>,
    /// The page's name on the website. A file can have more than one page.
    page: Option<String>,
    children: Vec<Entry>,
}

#[derive(Serialize)]
struct PageView {
    file: PathBuf,
    output: String,
}

#[derive(Serialize)]
struct ProblemView {
    file: PathBuf,
    /// Relative to the project's folder.
    shown: String,
    place: Option<(usize, usize)>,
    severity: &'static str,
    message: String,
}

#[derive(Serialize)]
pub struct TextView {
    text: String,
    version: u32,
    changed: bool,
}

#[derive(Deserialize)]
pub struct ChangeFrom {
    from: usize,
    to: usize,
    text: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Offers {
    from: usize,
    only_if_asked: bool,
    offers: Vec<OfferView>,
}

#[derive(Serialize)]
struct OfferView {
    kind: &'static str,
    label: String,
    text: String,
    cursor: usize,
    about: Option<String>,
    required: bool,
}

#[derive(Serialize)]
pub struct Preview {
    html: String,
    /// The page's name on the website.
    output: String,
}

pub struct Served {
    pub bytes: Vec<u8>,
    pub kind: &'static str,
}

impl Engine {
    /// Opens a project, and forgets the one before. The caller has asked about unsaved changes.
    pub fn open(&mut self, path: PathBuf) -> Result<ProjectView, String> {
        let files = Files::new();
        let project = Project::open(&path, &files).map_err(|e| e.to_string())?;
        *self = Engine { path, project: Some(project), files, ..Engine::default() };
        self.view()
    }

    /// Reads the project again, with what's typed in it.
    pub fn check(&mut self) -> Result<ProjectView, String> {
        let mut files = Files::new();
        for (path, open) in &self.open {
            files.set_text(path.clone(), open.text.text().into());
        }
        self.files = files;
        self.project = Some(Project::open(&self.path, &self.files).map_err(|e| e.to_string())?);
        self.view()
    }

    fn project(&self) -> Result<&Project, String> {
        self.project.as_ref().ok_or_else(|| "No project is open".into())
    }

    fn view(&self) -> Result<ProjectView, String> {
        let project = self.project()?;
        Ok(ProjectView {
            title: project.title.clone(),
            format: project.format.to_string(),
            folder: project.folder.clone(),
            root: project.root.clone(),
            tree: entries(project, &project.tree),
            pages: project.pages.iter().map(|p| PageView { file: p.file.clone(), output: p.output.clone() }).collect(),
            problems: project.problems.iter().map(|p| ProblemView {
                shown: frames_core::paths::relative(&project.folder, &p.file).unwrap_or_else(|| p.file.display().to_string()),
                file: p.file.clone(),
                place: p.place,
                severity: match p.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                    Severity::NotYet => "not-yet",
                },
                message: p.message.clone(),
            }).collect(),
            versions: self.open.iter().map(|(path, o)| (path.clone(), o.version)).collect(),
        })
    }

    pub fn open_file(&mut self, path: PathBuf) -> Result<TextView, String> {
        if !self.open.contains_key(&path) {
            let text = Text::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            self.files.set_text(path.clone(), text.text().into());
            self.open.insert(path.clone(), Open { text, version: 0 });
        }
        let open = &self.open[&path];
        Ok(TextView { text: open.text.shown(), version: open.version, changed: open.text.is_changed() })
    }

    fn opened(&mut self, path: &Path) -> Result<&mut Open, String> {
        self.open.get_mut(path).ok_or_else(|| format!("{} isn't open", path.display()))
    }

    /// Makes changes that were made to this version of the text. Gives the new version.
    pub fn change(&mut self, path: &Path, version: u32, changes: Vec<ChangeFrom>, length: usize) -> Result<u32, String> {
        let open = self.opened(path)?;
        let changes: Vec<Change> = changes.into_iter().map(|c| Change { span: c.from..c.to, text: c.text }).collect();
        if open.version != version || !open.text.change(&changes, length) {
            return Err("The editor and Frames don't have the same text any more, so nothing more is saved. Copy what you need, and \
                        open the project again.".into());
        }
        open.version += 1;
        let (version, text) = (open.version, open.text.text().to_string());
        self.files.set_text(path.into(), text);
        Ok(version)
    }

    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        self.opened(path)?.text.save().map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn save_all(&mut self) -> Result<(), String> {
        let failed: Vec<String> = self.open.iter_mut()
            .filter(|(_, o)| o.text.is_changed())
            .filter_map(|(path, o)| o.text.save().err().map(|e| format!("{}: {e}", path.display())))
            .collect();
        if failed.is_empty() { Ok(()) } else { Err(failed.join("\n")) }
    }

    pub fn complete(&mut self, path: &Path, place: usize) -> Result<Option<Offers>, String> {
        let open = self.open.get(path).ok_or("The file isn't open")?;
        let Some(byte) = open.text.byte(place) else { return Ok(None) };
        let Some(found) = completion::complete(path, open.text.text(), byte, &mut self.files) else { return Ok(None) };
        let offers = found.offers.into_iter().map(|o| OfferView {
            kind: match o.kind {
                OfferKind::Element => "element",
                OfferKind::Attribute => "attribute",
                OfferKind::Value => "value",
                OfferKind::EndTag => "end tag",
            },
            cursor: o.text[..o.cursor].encode_utf16().count(),
            label: o.label,
            text: o.text,
            about: o.about,
            required: o.required,
        }).collect();
        Ok(Some(Offers { from: open.text.place(found.from), only_if_asked: found.only_if_asked, offers }))
    }

    /// A page of a file, as it would be published: the one with this name, or else the first. None for a file that isn't on
    /// a page, such as a map.
    pub fn preview(&mut self, path: &Path, page: Option<&str>) -> Result<Option<Preview>, String> {
        let project = self.project()?;
        let named = page.and_then(|name| project.pages.iter().position(|p| p.output == name && p.file == path));
        let Some(number) = named.or_else(|| project.page_of.get(path).copied()) else { return Ok(None) };
        let output = project.pages[number].output.clone();
        let (html, shown) = site::page(project, &self.files, number);
        self.shown.extend(shown);
        Ok(Some(Preview { html, output }))
    }

    /// A file that a preview shows. Nothing else of the disk can be had this way.
    pub fn serve(&self, name: &str) -> Option<Served> {
        if name == site::STYLE {
            return Some(Served { bytes: site::STYLE_SHEET.into(), kind: "text/css" });
        }
        let file = self.shown.get(name)?;
        let extension = file.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let kind = match extension.as_str() {
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "bmp" => "image/bmp",
            "css" => "text/css",
            _ => return None,
        };
        Some(Served { bytes: std::fs::read(file).ok()?, kind })
    }
}

fn entries(project: &Project, nodes: &[Node]) -> Vec<Entry> {
    nodes.iter().map(|n| {
        let page = match &n.to {
            NodeTo::Page(p, _) => Some(project.pages[*p].output.clone()),
            _ => None,
        };
        let (kind, file) = match &n.to {
            NodeTo::Page(p, _) => ("page", Some(project.pages[*p].file.clone())),
            NodeTo::Heading => ("heading", None),
            NodeTo::External(_) => ("external", None),
            NodeTo::File(file) => ("file", Some(file.clone())),
            NodeTo::Missing(file) => ("missing", Some(file.clone())),
        };
        Entry { title: n.title.clone(), kind, file, page, children: entries(project, &n.children) }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guide() -> (tempfile::TempDir, Engine, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("m.ditamap"), "<map><title>Guide</title><topicref href='a.dita'/></map>").unwrap();
        let topic = "<topic id='a'>\r\n<title>One</title>\r\n<body><image href='i.svg'/><image href='../out.svg'/></body>\r\n</topic>\r\n";
        std::fs::write(dir.path().join("a.dita"), topic).unwrap();
        std::fs::write(dir.path().join("i.svg"), "<svg/>").unwrap();
        std::fs::write(dir.path().join("private.svg"), "<svg/>").unwrap();
        let mut engine = Engine::default();
        engine.open(dir.path().into()).unwrap();
        let file = dir.path().join("a.dita");
        (dir, engine, file)
    }

    fn typed(at: usize, text: &str) -> Vec<ChangeFrom> {
        vec![ChangeFrom { from: at, to: at, text: text.into() }]
    }

    #[test]
    fn typing_shows_before_it_is_saved() {
        let (_dir, mut engine, file) = guide();
        let text = engine.open_file(file.clone()).unwrap().text;
        assert!(!text.contains('\r'));
        let at = text.find("One").unwrap();
        assert_eq!(engine.change(&file, 0, typed(at, "Number "), text.len() + 7), Ok(1));
        let view = engine.check().unwrap();
        assert_eq!((view.tree[0].title.as_str(), view.versions[&file]), ("Number One", 1));
        assert!(engine.preview(&file, None).unwrap().unwrap().html.contains("<h1>Number One</h1>"));
        assert!(!std::fs::read_to_string(&file).unwrap().contains("Number"));
        engine.save_all().unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("<title>Number One</title>\r\n"));
    }

    #[test]
    fn a_file_can_have_more_pages() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("b.xml");
        let chapter = |id: &str| format!("<chapter xml:id='{id}'><title>{id}</title><para/></chapter>");
        let text = format!("<book xmlns='http://docbook.org/ns/docbook' version='5.1'><title>B</title>{}{}</book>", chapter("one"), chapter("two"));
        std::fs::write(&file, text).unwrap();
        let mut engine = Engine::default();
        let view = engine.open(file.clone()).unwrap();
        let page = view.tree[1].page.clone().unwrap();
        assert!(engine.preview(&file, Some(&page)).unwrap().unwrap().html.contains("<h1>two</h1>"));
        // a page that's gone, because its id was changed, leaves the first
        assert!(engine.preview(&file, Some("gone.html")).unwrap().unwrap().html.contains("<h1>B</h1>"));
    }

    #[test]
    fn a_change_to_another_version_is_refused() {
        let (_dir, mut engine, file) = guide();
        let length = engine.open_file(file.clone()).unwrap().text.len();
        engine.change(&file, 0, typed(0, " "), length + 1).unwrap();
        assert!(engine.change(&file, 0, typed(0, " "), length + 2).is_err());
        assert!(engine.change(&file, 1, typed(0, " "), length).is_err());
        assert_eq!(engine.change(&file, 1, typed(0, " "), length + 2), Ok(2));
    }

    #[test]
    fn a_preview_can_only_have_the_files_it_shows() {
        let (_dir, mut engine, file) = guide();
        assert!(engine.serve("i.svg").is_none());
        engine.preview(&file, None).unwrap();
        assert_eq!(engine.serve("i.svg").unwrap().kind, "image/svg+xml");
        assert!(engine.serve(site::STYLE).is_some());
        for name in ["private.svg", "a.dita", "../a.dita", "/etc/passwd"] {
            assert!(engine.serve(name).is_none(), "{name}");
        }
    }

    #[test]
    fn a_job_that_fails_leaves_the_rest() {
        let (_dir, engine, _) = guide();
        let path = engine.path.clone();
        let handle = Handle::start();
        let ask = |work: fn(&mut Engine) -> Result<usize, String>| tauri::async_runtime::block_on(handle.ask(work));
        let opened = tauri::async_runtime::block_on(handle.ask(move |e| e.open(path)));
        assert!(opened.is_ok());
        assert!(ask(|_| panic!("on purpose")).unwrap_err().contains("still there"));
        assert_eq!(ask(|e| Ok(e.project()?.pages.len())), Ok(1));
    }
}

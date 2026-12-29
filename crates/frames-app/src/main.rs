//! The window of Pyroxene Frames.
//!
//! The page in the window shows things and sends what's typed. Everything else happens in `frames-core`, which
//! [`engine`] keeps on a thread of its own.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod engine;
#[cfg(feature = "measure")]
mod measure;

use engine::{ChangeFrom, Handle, Offers, Preview, ProjectView, TextView};
use frames_core::project::absolute;
use std::path::PathBuf;
use tauri::http::{Response, StatusCode, header};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogResult};

/// The project named on the command line.
struct First(Option<PathBuf>);

#[tauri::command]
async fn first_project(first: State<'_, First>, engine: State<'_, Handle>) -> Result<Option<ProjectView>, String> {
    match first.0.clone() {
        Some(path) => engine.ask(move |e| e.open(path)).await.map(Some),
        None => Ok(None),
    }
}

/// Asks for a folder and opens it. None if there wasn't one chosen.
#[tauri::command]
async fn choose_project(app: AppHandle, engine: State<'_, Handle>) -> Result<Option<ProjectView>, String> {
    if !settle_unsaved(&app).await? {
        return Ok(None);
    }
    let (answer, mut answers) = tauri::async_runtime::channel(1);
    app.dialog().file().set_title("Open a project's folder").pick_folder(move |folder| {
        let _ = answer.try_send(folder);
    });
    let Some(folder) = answers.recv().await.flatten() else { return Ok(None) };
    let folder = folder.into_path().map_err(|e| e.to_string())?;
    engine.ask(move |e| e.open(folder)).await.map(Some)
}

#[tauri::command]
async fn open_file(file: PathBuf, engine: State<'_, Handle>) -> Result<TextView, String> {
    engine.ask(move |e| e.open_file(file)).await
}

#[tauri::command]
async fn change(file: PathBuf, version: u32, changes: Vec<ChangeFrom>, length: usize, engine: State<'_, Handle>) -> Result<u32, String> {
    engine.ask(move |e| e.change(&file, version, changes, length)).await
}

#[tauri::command]
async fn complete(file: PathBuf, place: usize, engine: State<'_, Handle>) -> Result<Option<Offers>, String> {
    engine.ask(move |e| e.complete(&file, place)).await
}

#[tauri::command]
async fn check(engine: State<'_, Handle>) -> Result<ProjectView, String> {
    engine.ask(|e| e.check()).await
}

#[tauri::command]
async fn preview(file: PathBuf, page: Option<String>, engine: State<'_, Handle>) -> Result<Option<Preview>, String> {
    engine.ask(move |e| e.preview(&file, page.as_deref())).await
}

#[tauri::command]
async fn save(file: PathBuf, engine: State<'_, Handle>) -> Result<(), String> {
    engine.ask(move |e| e.save(&file)).await
}

/// Asks what to do with unsaved changes, if there are any. False when the answer is to go back.
async fn settle_unsaved(app: &AppHandle) -> Result<bool, String> {
    let engine = app.state::<Handle>().inner().clone();
    let what = match engine.unsaved() {
        0 => return Ok(true),
        1 => "One file has changes that aren't saved.".to_string(),
        n => format!("{n} files have changes that aren't saved."),
    };
    let (yes, no, cancel) = ("Save", "Don't save", "Cancel");
    let (answer, mut answers) = tauri::async_runtime::channel(1);
    app.dialog()
        .message(what)
        .title("Pyroxene Frames")
        .buttons(MessageDialogButtons::YesNoCancelCustom(yes.into(), no.into(), cancel.into()))
        .show_with_result(move |result| {
            let _ = answer.try_send(result);
        });
    match answers.recv().await {
        Some(MessageDialogResult::Yes) => {}
        Some(MessageDialogResult::Custom(c)) if c == yes => {}
        Some(MessageDialogResult::No) => return Ok(true),
        Some(MessageDialogResult::Custom(c)) if c == no => return Ok(true),
        _ => return Ok(false),
    }
    engine.ask(|e| e.save_all()).await.map(|()| true)
}

/// Closes the window, once nothing would be lost.
fn close(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        match settle_unsaved(&app).await {
            Ok(true) => app.exit(0),
            Ok(false) => {}
            Err(e) => app.dialog().message(e).title("Pyroxene Frames").show(|_| {}),
        }
    });
}

/// Is this a link in the preview? The preview never goes anywhere itself: the window opens the topic instead.
fn is_preview(url: &tauri::Url) -> bool {
    url.scheme() == "preview" || url.host_str() == Some("preview.localhost")
}

/// Is this address one of the window's own? A document could name any other, and then the page would go online.
fn is_ours(url: &tauri::Url) -> bool {
    match (url.scheme(), url.host_str()) {
        ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost")) => true,
        ("about", _) => matches!(url.path(), "srcdoc" | "blank"),
        ("http", Some("localhost")) => tauri::is_dev() && url.port() == Some(5173),
        _ => false,
    }
}

fn main() {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let first = path.map(|p| absolute(&p).unwrap_or(p));
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(First(first))
        .manage(Handle::start())
        .register_asynchronous_uri_scheme_protocol("preview", |context, request, responder| {
            let engine = context.app_handle().state::<Handle>().inner().clone();
            let name = frames_core::paths::percent_decode(request.uri().path().trim_start_matches('/'));
            engine.send(move |e| e.serve(&name), move |served| {
                let answer = Response::builder()
                    // these files are the project's, so nothing in them may run or fetch anything
                    .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; sandbox")
                    .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                    .header(header::CACHE_CONTROL, "no-store");
                let answer = match served.flatten() {
                    Some(s) => answer.header(header::CONTENT_TYPE, s.kind).body(s.bytes),
                    None => answer.status(StatusCode::NOT_FOUND).body(vec![]),
                };
                responder.respond(answer.expect("the headers are fixed"));
            });
        })
        .setup(|app| {
            let handle = app.handle().clone();
            WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Pyroxene Frames")
                .inner_size(1280.0, 800.0)
                .min_inner_size(640.0, 400.0)
                .on_navigation(move |url| {
                    if is_preview(url) {
                        let _ = handle.emit("link", url.as_str());
                    }
                    is_ours(url)
                })
                .build()?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.state::<Handle>().unsaved() > 0
            {
                api.prevent_close();
                close(window.app_handle().clone());
            }
        });
    #[cfg(not(feature = "measure"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        first_project, choose_project, open_file, change, complete, check, preview, save
    ]);
    #[cfg(feature = "measure")]
    let builder = builder.manage(measure::Started::now()).invoke_handler(tauri::generate_handler![
        first_project, choose_project, open_file, change, complete, check, preview, save, measure::since_start, measure::measured
    ]);
    if let Err(e) = builder.run(tauri::generate_context!()) {
        eprintln!("Pyroxene Frames can't open its window: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::{is_ours, is_preview};

    #[test]
    fn only_our_own_pages_open_in_the_window() {
        let ours = |url: &str| is_ours(&url.parse().unwrap());
        assert!(ours("tauri://localhost/index.html") && ours("http://tauri.localhost/") && ours("about:srcdoc"));
        for url in ["https://example.com/", "file:///etc/passwd", "tauri://example.com/", "about:config", "preview://localhost/a.html"] {
            assert!(!ours(url), "{url}");
        }
        let link = |url: &str| is_preview(&url.parse().unwrap());
        assert!(link("preview://localhost/a.html#b") && link("http://preview.localhost/a.html"));
        assert!(!link("https://example.com/preview"));
    }
}

mod audio;
mod convert;
mod download;
mod files;
mod history;
mod naming;
mod proc;
mod quality;
mod queue;
mod search;
mod settings;
mod source;
mod tags;
mod tools;
mod updates;

use queue::{Failure, Queue, View};
use serde::Serialize;
use settings::Settings;
use source::{Listing, Track};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

/// More than two at once tends to get throttled by YouTube (carried over from playlist-mp3).
const PARALLEL_DOWNLOADS: usize = 2;
/// FFmpeg runs these at low priority; two keeps the PC usable next to DJ software.
const PARALLEL_CONVERSIONS: usize = 2;
/// A check keeps one processor core busy for a second or two.
const PARALLEL_CHECKS: usize = 2;

struct App {
    settings: Mutex<Settings>,
    settings_file: PathBuf,
    /// Shown once, after start.
    notice: Mutex<Option<String>>,
    tools: Arc<tools::Tools>,
    history: Arc<history::History>,
    downloads: Arc<Queue<download::Spec>>,
    converts: Arc<Queue<convert::Spec>>,
    checks: Arc<Queue<PathBuf>>,
    reading: Mutex<proc::Stop>,
}

/// Errors reach the interface as a sentence plus the tool's own words.
#[derive(Serialize)]
struct Problem {
    message: String,
    detail: String,
}

impl From<Failure> for Problem {
    fn from(f: Failure) -> Self {
        Problem { message: f.message, detail: f.detail }
    }
}

impl From<String> for Problem {
    fn from(message: String) -> Self {
        Problem { message, detail: String::new() }
    }
}

type Reply<T> = Result<T, Problem>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Start {
    settings: Settings,
    notice: Option<String>,
    ytdlp_version: String,
    app_version: String,
}

#[tauri::command]
fn start(app: AppHandle, state: State<App>) -> Start {
    Start {
        settings: state.settings.lock().unwrap().clone(),
        notice: state.notice.lock().unwrap().take(),
        ytdlp_version: state.tools.ytdlp_version(),
        app_version: app.package_info().version.to_string(),
    }
}

#[tauri::command]
fn save_settings(state: State<App>, settings: Settings) -> Reply<()> {
    settings.check()?;
    let data = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
    files::write_atomic(&state.settings_file, &data)
        .map_err(|e| format!("Could not save the settings to {}: {e}", state.settings_file.display()))?;
    *state.settings.lock().unwrap() = settings;
    Ok(())
}

/// The real naming code on a sample, so the preview can't differ from the result.
#[tauri::command]
fn preview_name(template: String) -> Reply<String> {
    naming::check_template(&template)?;
    let n = naming::resolve("Bicep - Glue (Hammer Remix) (Official Video) [HD]", "", "", "", "Bicep");
    Ok(naming::file_stem(&template, &naming::Names { album: "Glue EP".into(), ..n }))
}

#[tauri::command(async)]
fn read_link(state: State<App>, link: String) -> Reply<Listing> {
    let stop = proc::Stop::default();
    std::mem::replace(&mut *state.reading.lock().unwrap(), stop.clone()).stop();
    Ok(source::read_link(&state.tools, &link, &stop)?)
}

#[tauri::command]
fn cancel_reading(state: State<App>) {
    state.reading.lock().unwrap().stop();
}

/// Which of these videos were downloaded before, and where to.
#[tauri::command]
fn downloaded(state: State<App>, ids: Vec<String>) -> HashMap<String, PathBuf> {
    ids.into_iter().filter_map(|id| state.history.get(&id).map(|e| (id, e.path))).collect()
}

#[tauri::command]
fn download(state: State<App>, tracks: Vec<Track>, playlist: Option<String>, again: bool) {
    let settings = state.settings.lock().unwrap().clone();
    let subfolder = playlist.filter(|_| settings.playlist_folders);
    let jobs = tracks
        .into_iter()
        .map(|t| {
            let view = View::new("downloads", t.id.clone(), t.artist, t.title, t.seconds);
            (download::Spec { id: t.id, subfolder: subfolder.clone(), settings: settings.clone(), again }, view)
        })
        .collect();
    state.downloads.add(jobs);
}

#[tauri::command(async)]
fn search(state: State<App>, query: String, videos: bool, more: Option<String>) -> Reply<search::Page> {
    Ok(search::search(&state.tools, &query, videos, more)?)
}

/// Lists the audio and video files among these files and folders.
#[tauri::command(async)]
fn scan_files(paths: Vec<PathBuf>) -> Vec<Track> {
    convert::scan(paths)
}

#[tauri::command]
fn convert_files(state: State<App>, tracks: Vec<Track>) {
    let s = state.settings.lock().unwrap().clone();
    let jobs = tracks
        .into_iter()
        .map(|t| {
            let spec = convert::Spec {
                input: PathBuf::from(&t.id),
                folder: s.convert_folder.clone(),
                format: s.convert_format,
                quality: s.convert_quality,
            };
            (spec, View::new("converts", t.id, t.artist, t.title, t.seconds))
        })
        .collect();
    state.converts.add(jobs);
}

#[tauri::command]
fn check_files(state: State<App>, tracks: Vec<Track>) {
    let jobs = tracks.into_iter().map(|t| (PathBuf::from(&t.id), View::new("checks", t.id, t.artist, t.title, t.seconds))).collect();
    state.checks.add(jobs);
}

#[tauri::command(async)]
fn stop_jobs(state: State<App>, queue: String, ids: Option<Vec<String>>) {
    match queue.as_str() {
        "converts" => state.converts.stop(ids.as_deref()),
        "checks" => state.checks.stop(ids.as_deref()),
        _ => state.downloads.stop(ids.as_deref()),
    }
}

#[tauri::command]
fn retry_jobs(state: State<App>, queue: String, ids: Vec<String>) {
    match queue.as_str() {
        "converts" => state.converts.retry(&ids),
        "checks" => state.checks.retry(&ids),
        _ => state.downloads.retry(&ids),
    }
}

#[tauri::command(async)]
fn pick_folder(app: AppHandle, window: tauri::WebviewWindow, current: PathBuf) -> Option<PathBuf> {
    let mut d = app.dialog().file().set_parent(&window);
    // The nearest folder that exists, as the default one is only made when needed.
    if let Some(dir) = current.ancestors().find(|p| p.is_dir()) {
        d = d.set_directory(dir);
    }
    d.blocking_pick_folder()?.into_path().ok()
}

#[tauri::command(async)]
fn pick_files(app: AppHandle, window: tauri::WebviewWindow) -> Vec<PathBuf> {
    let files = app.dialog().file().set_parent(&window).blocking_pick_files().unwrap_or_default();
    files.into_iter().filter_map(|f| f.into_path().ok()).collect()
}

/// Shows a saved file in Explorer or Finder, or opens a folder.
#[tauri::command]
fn reveal(app: AppHandle, path: PathBuf) -> Reply<()> {
    if path.is_file() {
        return app.opener().reveal_item_in_dir(&path).map_err(|e| e.to_string().into());
    }
    if path.is_dir() {
        return app.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(|e| e.to_string().into());
    }
    Err(format!("{} isn't there anymore. It may have been moved or renamed.", path.display()).into())
}

const SOURCE_URL: &str = "https://github.com/peltekovski/ytmusic";

#[tauri::command]
fn open_source_page(app: AppHandle) -> Reply<()> {
    app.opener().open_url(SOURCE_URL, None::<&str>).map_err(|e| format!("Could not open {SOURCE_URL}: {e}").into())
}

#[tauri::command(async)]
fn update_ytdlp(state: State<App>) -> Reply<Option<String>> {
    if state.downloads.busy() {
        return Err("Downloads are running. Check for an update when they're finished.".to_string().into());
    }
    Ok(state.tools.update_ytdlp()?)
}

fn setup(app: &mut tauri::App) -> Result<App, String> {
    let path = |r: tauri::Result<PathBuf>, what: &str| r.map_err(|e| format!("Windows did not name the {what} folder: {e}"));
    let data = path(app.path().app_local_data_dir(), "app data")?;
    let music = path(app.path().audio_dir(), "Music")?;
    let resources = path(app.path().resource_dir(), "install")?;

    let settings_file = data.join("settings.json");
    let (settings, notice) = Settings::load(&settings_file, &music);
    let tools = Arc::new(tools::Tools::open(resources.join("tools"), data.clone())?);
    let history = Arc::new(history::History::open(data.join("history.json"))?);

    let handle = app.handle().clone();
    let emit = Arc::new(move |v: View| {
        // Fails only while the window is closing.
        let _ = handle.emit("job", v);
    });
    let (t, h) = (tools.clone(), history.clone());
    let downloads = Queue::start(PARALLEL_DOWNLOADS, emit.clone(), move |s, r| download::run(&t, &h, s, r));
    let t = tools.clone();
    let converts = Queue::start(PARALLEL_CONVERSIONS, emit.clone(), move |s, r| convert::run(&t, s, r));
    let (t, h) = (tools.clone(), history.clone());
    let checks = Queue::start(PARALLEL_CHECKS, emit, move |f: &PathBuf, r| quality::run(&t, &h, f, r));
    Ok(App {
        settings: Mutex::new(settings),
        settings_file,
        notice: Mutex::new(notice),
        tools,
        history,
        downloads,
        converts,
        checks,
        reading: Mutex::new(proc::Stop::default()),
    })
}

pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build()).manage(updates::Pending::default());
    builder
        // One window only: two would fight over the history and the scratch folder.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            match setup(app) {
                Ok(state) => {
                    app.manage(state);
                }
                Err(e) => {
                    app.dialog().message(e).title("YTMusic can't start").blocking_show();
                    std::process::exit(1);
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            start, save_settings, preview_name, read_link, cancel_reading, downloaded, download,
            search, scan_files, convert_files, check_files, stop_jobs, retry_jobs, pick_folder, pick_files, reveal, open_source_page, update_ytdlp,
            updates::check_app_update, updates::install_app_update
        ])
        .build(tauri::generate_context!())
        .expect("error while starting YTMusic")
        .run(|app, event| {
            // Windows ends the tools with the app by itself; other systems don't.
            if let (tauri::RunEvent::Exit, Some(state)) = (event, app.try_state::<App>()) {
                state.reading.lock().unwrap().stop();
                state.downloads.stop(None);
                state.converts.stop(None);
                state.checks.stop(None);
            }
        });
}

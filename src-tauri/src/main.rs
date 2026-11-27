#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod store;

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_dialog::DialogExt;

/// Set once the window's script is running and can save before a quit.
struct Ready(AtomicBool);

type Result<T> = std::result::Result<T, String>;

fn e(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// What Acorn remembers between launches, kept outside the library.
#[derive(Serialize, Deserialize, Default)]
struct Settings {
    /// The folder of novels, when the writer has chosen one.
    library: Option<PathBuf>,
}

fn settings_path(app: &AppHandle) -> Result<PathBuf> {
    Ok(app.path().app_config_dir().map_err(e)?.join("settings.json"))
}

fn settings(app: &AppHandle) -> Settings {
    settings_path(app)
        .and_then(|path| fs::read_to_string(path).map_err(e))
        .and_then(|raw| serde_json::from_str(&raw).map_err(e))
        .unwrap_or_default()
}

fn remember(app: &AppHandle, settings: &Settings) -> Result<()> {
    let path = settings_path(app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(e)?;
    }
    fs::write(path, serde_json::to_string_pretty(settings).map_err(e)?).map_err(e)
}

/// iCloud Drive's folder on this Mac, if iCloud Drive is turned on.
fn icloud_drive(app: &AppHandle) -> Option<PathBuf> {
    let drive = app
        .path()
        .home_dir()
        .ok()?
        .join("Library/Mobile Documents/com~apple~CloudDocs");
    drive.is_dir().then_some(drive)
}

/// Where Google Drive for desktop keeps its accounts on this Mac.
fn cloud_storage(app: &AppHandle) -> Option<PathBuf> {
    Some(app.path().home_dir().ok()?.join("Library/CloudStorage"))
}

/// The "My Drive" folder of Google Drive for desktop, if it is installed
/// and signed in. Files put there sync to Google Drive as plain files.
fn google_drive(app: &AppHandle) -> Option<PathBuf> {
    let mut accounts: Vec<PathBuf> = fs::read_dir(cloud_storage(app)?)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("GoogleDrive-"))
        .map(|entry| entry.path())
        .collect();
    accounts.sort();
    let account = accounts.into_iter().next()?;
    let my_drive = account.join("My Drive");
    Some(if my_drive.is_dir() { my_drive } else { account })
}

/// Where novels live unless the writer chose somewhere else: an Acorn folder
/// in iCloud Drive, or in Documents when iCloud Drive is off.
fn default_library(app: &AppHandle) -> Result<PathBuf> {
    match icloud_drive(app) {
        Some(drive) => Ok(drive.join("Acorn")),
        None => app
            .path()
            .document_dir()
            .map(|documents| documents.join("Acorn"))
            .map_err(e),
    }
}

/// The folder of novels. They are plain files, so whatever syncs that folder
/// (iCloud Drive, Google Drive) syncs the novels.
fn library(app: &AppHandle) -> Result<PathBuf> {
    match settings(app).library {
        Some(path) => Ok(path),
        None => default_library(app),
    }
}

#[derive(Serialize)]
struct LibraryInfo {
    /// The folder, named as Finder shows it.
    path: String,
    /// "icloud", "google", "documents" or "folder".
    place: &'static str,
    /// Whether iCloud Drive is turned on.
    icloud: bool,
    /// Whether Google Drive for desktop is installed and signed in.
    google: bool,
}

fn place(app: &AppHandle, lib: &Path) -> &'static str {
    let within = |root: Option<PathBuf>| root.is_some_and(|root| lib.starts_with(root));
    if within(icloud_drive(app)) {
        "icloud"
    } else if within(cloud_storage(app)) {
        "google"
    } else if within(app.path().document_dir().ok()) {
        "documents"
    } else {
        "folder"
    }
}

#[tauri::command]
fn library_info(app: AppHandle) -> Result<LibraryInfo> {
    let lib = library(&app)?;
    // Name the folder the way Finder does, not by where the Mac hides it.
    let under = |root: Option<PathBuf>, name: &str| {
        let rest = lib.strip_prefix(root?).ok()?;
        Some(format!("{name}/{}", rest.display()))
    };
    let shown = under(icloud_drive(&app), "iCloud Drive")
        .or_else(|| under(google_drive(&app), "Google Drive"))
        .or_else(|| under(app.path().home_dir().ok(), "~"))
        .unwrap_or_else(|| lib.display().to_string());
    Ok(LibraryInfo {
        path: shown,
        place: place(&app, &lib),
        icloud: icloud_drive(&app).is_some(),
        google: google_drive(&app).is_some(),
    })
}

#[derive(Serialize)]
struct Moved {
    /// The writer closed the folder chooser without choosing.
    cancelled: bool,
    /// How many novels were copied from the old folder into the new one.
    copied: usize,
}

/// Keeps the novels somewhere else from now on: "icloud", "google", or
/// "choose" to ask for a folder. Novels in the old folder are copied across
/// and the old folder is left as it was.
#[tauri::command]
async fn move_library(app: AppHandle, place: String) -> Result<Moved> {
    let old = library(&app)?;
    let new = match place.as_str() {
        "icloud" => icloud_drive(&app)
            .ok_or("iCloud Drive is turned off on this Mac.")?
            .join("Acorn"),
        "google" => google_drive(&app)
            .ok_or("Google Drive for desktop isn’t set up on this Mac.")?
            .join("Acorn"),
        "choose" => {
            let mut dialog = app.dialog().file().set_title("Choose a folder for your novels");
            if let Some(start) = old.parent().filter(|parent| parent.is_dir()) {
                dialog = dialog.set_directory(start);
            }
            match dialog.blocking_pick_folder() {
                Some(folder) => folder.into_path().map_err(e)?,
                None => return Ok(Moved { cancelled: true, copied: 0 }),
            }
        }
        other => return Err(format!("\"{other}\" is not a place Acorn knows")),
    };
    // Make sure the new folder can be used before depending on it.
    store::list_novels(&new)?;
    // The old folder may be the very thing that could not be opened.
    let copied = store::copy_novels(&old, &new).unwrap_or(0);
    let chosen = (new != default_library(&app)?).then_some(new);
    remember(&app, &Settings { library: chosen })?;
    Ok(Moved { cancelled: false, copied })
}

/// Opens the part of System Settings where macOS lists which folders
/// Acorn may read.
#[tauri::command]
fn open_privacy_settings() {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders")
        .spawn();
}

/// Opens a novel's folder in Finder, or the folder of all novels when no
/// novel is given.
#[tauri::command]
fn show_in_finder(app: AppHandle, dir: Option<String>) -> Result<()> {
    let lib = library(&app)?;
    let folder = match dir {
        Some(dir) => store::novel_folder(&lib, &dir)?,
        None => lib,
    };
    if !folder.is_dir() {
        return Err("That folder is no longer there.".into());
    }
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").arg(&folder).spawn().map_err(e)?;
    Ok(())
}

fn reveal(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(not(target_os = "macos"))]
    let _ = path;
}

#[tauri::command]
fn ready(state: State<Ready>) {
    state.0.store(true, Ordering::Relaxed);
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn list_novels(app: AppHandle) -> Result<Vec<store::NovelSummary>> {
    store::list_novels(&library(&app)?)
}

#[tauri::command]
fn create_novel(app: AppHandle, title: String) -> Result<String> {
    store::create_novel(&library(&app)?, &title)
}

#[tauri::command]
fn open_novel(app: AppHandle, dir: String) -> Result<store::Novel> {
    store::open_novel(&library(&app)?, &dir)
}

#[tauri::command]
fn rename_novel(app: AppHandle, dir: String, title: String) -> Result<()> {
    store::rename_novel(&library(&app)?, &dir, &title)
}

#[tauri::command]
fn create_chapter(
    app: AppHandle,
    dir: String,
    title: String,
    after: Option<String>,
) -> Result<String> {
    store::create_chapter(&library(&app)?, &dir, &title, after.as_deref())
}

#[tauri::command]
fn read_chapter(app: AppHandle, dir: String, id: String) -> Result<String> {
    store::read_chapter(&library(&app)?, &dir, &id)
}

#[tauri::command]
fn save_chapter(
    app: AppHandle,
    dir: String,
    id: String,
    text: String,
    base: Option<String>,
) -> Result<bool> {
    store::save_chapter(&library(&app)?, &dir, &id, &text, base.as_deref())
}

#[tauri::command]
fn rename_chapter(app: AppHandle, dir: String, id: String, title: String) -> Result<()> {
    store::rename_chapter(&library(&app)?, &dir, &id, &title)
}

#[tauri::command]
fn reorder_chapters(app: AppHandle, dir: String, ids: Vec<String>) -> Result<()> {
    store::reorder_chapters(&library(&app)?, &dir, &ids)
}

#[tauri::command]
fn delete_chapter(app: AppHandle, dir: String, id: String) -> Result<()> {
    store::delete_chapter(&library(&app)?, &dir, &id)
}

#[tauri::command]
fn read_notes(app: AppHandle, dir: String, id: String) -> Result<Vec<store::Note>> {
    store::read_notes(&library(&app)?, &dir, &id)
}

#[tauri::command]
fn save_notes(app: AppHandle, dir: String, id: String, notes: Vec<store::Note>) -> Result<()> {
    store::save_notes(&library(&app)?, &dir, &id, &notes)
}

#[tauri::command]
fn export_manuscript(app: AppHandle, dir: String) -> Result<String> {
    let path = store::export_manuscript(&library(&app)?, &dir)?;
    reveal(&path);
    Ok(path.display().to_string())
}

/// Asks where to save, then writes the novel there as a zip. Returns the
/// path, or nothing if the writer closed the save panel.
#[tauri::command]
async fn export_archive(app: AppHandle, dir: String) -> Result<Option<String>> {
    let (name, bytes) = store::export_archive(&library(&app)?, &dir)?;
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Export as Zip")
        .set_file_name(name)
        .add_filter("Zip archive", &["zip"]);
    if let Ok(downloads) = app.path().download_dir() {
        dialog = dialog.set_directory(downloads);
    }
    let Some(target) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let path = target.into_path().map_err(e)?;
    fs::write(&path, bytes).map_err(e)?;
    reveal(&path);
    Ok(Some(path.display().to_string()))
}

/// Ask the window to save and then call `quit`. If its script never
/// started there is nothing unsaved, so leave straight away.
fn request_quit(app: &AppHandle) {
    if app.state::<Ready>().0.load(Ordering::Relaxed) && app.emit("save-and-quit", ()).is_ok() {
        return;
    }
    app.exit(0);
}

fn menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let item = |id: &str, label: &str, keys: &str| {
        MenuItemBuilder::with_id(id, label)
            .accelerator(keys)
            .build(app)
    };
    let acorn = SubmenuBuilder::new(app, "Acorn")
        .about(None)
        .separator()
        .item(&item("settings", "Settings…", "CmdOrCtrl+,")?)
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .item(&item("quit", "Quit Acorn", "CmdOrCtrl+Q")?)
        .build()?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&item("library", "All Novels", "CmdOrCtrl+O")?)
        .separator()
        .item(&item("export", "Export Manuscript", "CmdOrCtrl+E")?)
        .item(&item("export-zip", "Export as Zip…", "CmdOrCtrl+Shift+E")?)
        .separator()
        .item(&item("finder", "Show in Finder", "CmdOrCtrl+Shift+F")?)
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .separator()
        .item(&item("italic", "Italic", "CmdOrCtrl+I")?)
        .build()?;
    let chapter = SubmenuBuilder::new(app, "Chapter")
        .item(&item("new-chapter", "New Chapter", "CmdOrCtrl+N")?)
        .separator()
        .item(&item("previous", "Previous Chapter", "CmdOrCtrl+Alt+ArrowUp")?)
        .item(&item("next", "Next Chapter", "CmdOrCtrl+Alt+ArrowDown")?)
        .separator()
        .item(&item("move-up", "Move Chapter Up", "Ctrl+Alt+ArrowUp")?)
        .item(&item("move-down", "Move Chapter Down", "Ctrl+Alt+ArrowDown")?)
        .separator()
        .item(&item("add-note", "Add Margin Note", "CmdOrCtrl+Shift+N")?)
        .build()?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&item("read", "Read or Write", "CmdOrCtrl+R")?)
        .item(&item("paging", "Read in Pages or Scroll", "CmdOrCtrl+Shift+P")?)
        .item(&item("contents", "Show or Hide Contents", "CmdOrCtrl+\\")?)
        .item(&item("notes", "Show or Hide Margin Notes", "CmdOrCtrl+Shift+M")?)
        .separator()
        .fullscreen()
        .build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().build()?;
    MenuBuilder::new(app)
        .items(&[&acorn, &file, &edit, &chapter, &view, &window])
        .build()
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Ready(AtomicBool::new(false)))
        .menu(menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "quit" => request_quit(app),
            id => {
                let _ = app.emit("menu", id);
            }
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<Ready>().0.load(Ordering::Relaxed) {
                    api.prevent_close();
                    request_quit(window.app_handle());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            ready,
            quit,
            library_info,
            move_library,
            open_privacy_settings,
            show_in_finder,
            list_novels,
            create_novel,
            open_novel,
            rename_novel,
            create_chapter,
            read_chapter,
            save_chapter,
            rename_chapter,
            reorder_chapters,
            delete_chapter,
            read_notes,
            save_notes,
            export_manuscript,
            export_archive,
        ])
        .run(tauri::generate_context!())
        .expect("Acorn could not start");
}

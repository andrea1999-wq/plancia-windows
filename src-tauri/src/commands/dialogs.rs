//! The windows of the system to choose a file, a folder, or where to save.

use crate::{
    app,
    app::{heavy, test},
};
use std::path::{Path, PathBuf};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

pub async fn pick(title: String, folder: bool, filter: Option<(String, &'static [&'static str])>) -> Option<PathBuf> {
    heavy(move || {
        let mut d = app().h.dialog().file().set_title(title);
        if let Some(w) = app().h.get_webview_window("main") {
            d = d.set_parent(&w)
        }
        if let Some((n, x)) = filter {
            d = d.add_filter(n, x)
        }
        if folder { d.blocking_pick_folder() } else { d.blocking_pick_file() }
    })
    .await?
    .into_path()
    .ok()
}

pub async fn pick_many() -> Vec<PathBuf> {
    heavy(|| {
        let mut d = app().h.dialog().file();
        if let Some(w) = app().h.get_webview_window("main") {
            d = d.set_parent(&w)
        }
        d.blocking_pick_files()
    })
    .await
    .unwrap_or_default()
    .into_iter()
    .filter_map(|f| f.into_path().ok())
    .collect()
}

pub async fn save_as(name: String, dir: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(d) = test("PLANCIA_SALVA") {
        return Some(Path::new(&d).join(name));
    }
    heavy(move || {
        let mut d = app().h.dialog().file().set_file_name(name);
        if let Some(w) = app().h.get_webview_window("main") {
            d = d.set_parent(&w)
        }
        if let Some(x) = dir {
            d = d.set_directory(x)
        }
        d.blocking_save_file()
    })
    .await?
    .into_path()
    .ok()
}

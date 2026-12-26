use std::path::PathBuf;
use std::sync::Arc;

use mcdm_core::bridge::{start_server, BridgeHandle};
use mcdm_core::clipboard;
use mcdm_core::models::{
    is_valid_http_url, BrowserExtensionStatus, DownloadItemView, NewDownloadRequest, StoreSnapshot,
    ToolsStatus,
};
use mcdm_core::settings::AppSettings;
use mcdm_core::store::DownloadStore;
use mcdm_core::video::{get_ytdlp_version, locate_deno, locate_ffmpeg, locate_ytdlp, update_ytdlp};
use mcdm_core::windows_integration::{
    browsers_status, open_extensions_page, open_file_default, open_folder_in_explorer,
    prepare_extension_files, reveal_file_in_explorer, set_launch_at_login, BrowserKind,
};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::Mutex;
use uuid::Uuid;

pub struct AppState {
    pub store: Arc<DownloadStore>,
    pub bridge: Mutex<Option<BridgeHandle>>,
    pub bundled_ext_dir: PathBuf,
}

#[tauri::command]
pub fn get_snapshot(state: State<'_, AppState>) -> StoreSnapshot {
    state.store.snapshot()
}

#[tauri::command]
pub fn add_download(
    state: State<'_, AppState>,
    req: NewDownloadRequest,
) -> Result<DownloadItemView, String> {
    if !is_valid_http_url(&req.url) {
        return Err("Invalid HTTP/HTTPS URL".to_string());
    }
    Ok(state.store.add(req))
}

#[tauri::command]
pub fn pause_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state.store.pause(uuid);
    Ok(())
}

#[tauri::command]
pub fn resume_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state.store.resume(uuid);
    Ok(())
}

#[tauri::command]
pub fn cancel_download(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state.store.cancel(uuid);
    Ok(())
}

#[tauri::command]
pub fn remove_download(
    state: State<'_, AppState>,
    id: String,
    delete_file: Option<bool>,
) -> Result<(), String> {
    let uuid = Uuid::parse_str(&id).map_err(|e| e.to_string())?;
    state.store.remove(uuid, delete_file.unwrap_or(false));
    Ok(())
}

#[tauri::command]
pub fn clear_completed(state: State<'_, AppState>) {
    state.store.clear_completed();
}

#[tauri::command]
pub fn pause_all(state: State<'_, AppState>) {
    state.store.pause_all();
}

#[tauri::command]
pub fn resume_all(state: State<'_, AppState>) {
    state.store.resume_all();
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> AppSettings {
    state.store.settings()
}

#[tauri::command]
pub async fn update_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    let prev = state.store.settings();
    let saved = state.store.update_settings(settings);

    if prev.launch_at_login != saved.launch_at_login {
        let _ = set_launch_at_login(saved.launch_at_login);
    }

    if prev.server_port != saved.server_port {
        let mut guard = state.bridge.lock().await;
        if let Some(old) = guard.take() {
            old.stop();
        }
        match start_server(state.store.clone(), saved.server_port).await {
            Ok(h) => *guard = Some(h),
            Err(e) => return Err(e),
        }
    }
    Ok(saved)
}

#[tauri::command]
pub async fn get_tools_status(state: State<'_, AppState>) -> Result<ToolsStatus, String> {
    let settings = state.store.settings();
    let data_dir = state.store.data_dir().to_path_buf();
    let ytdlp_path = locate_ytdlp(&settings.ytdlp_path, &data_dir);
    let ytdlp_version = match &ytdlp_path {
        Some(p) => get_ytdlp_version(p).await,
        None => None,
    };
    let ffmpeg_path = locate_ffmpeg(&data_dir);
    let deno_path = locate_deno(&data_dir);
    Ok(ToolsStatus {
        ytdlp_path,
        ytdlp_version,
        ffmpeg_path,
        deno_path,
    })
}

#[tauri::command]
pub async fn update_ytdlp_cmd(state: State<'_, AppState>) -> Result<String, String> {
    update_ytdlp(state.store.data_dir()).await
}

#[tauri::command]
pub fn get_browsers_status(state: State<'_, AppState>) -> Vec<BrowserExtensionStatus> {
    let (conns, vers) = state.store.extension_maps();
    browsers_status(&conns, &vers)
}

#[tauri::command]
pub fn prepare_browser_extension(
    state: State<'_, AppState>,
    browser_id: String,
) -> Result<String, String> {
    let kind = BrowserKind::from_id(&browser_id)
        .ok_or_else(|| format!("Unknown browser: {browser_id}"))?;
    let path = prepare_extension_files(kind, &state.bundled_ext_dir, state.store.data_dir())
        .map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn open_browser_extensions_page(browser_id: String) -> Result<(), String> {
    let kind = BrowserKind::from_id(&browser_id)
        .ok_or_else(|| format!("Unknown browser: {browser_id}"))?;
    open_extensions_page(kind).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_extension_folder(browser_id: String) -> Result<(), String> {
    let kind = BrowserKind::from_id(&browser_id)
        .ok_or_else(|| format!("Unknown browser: {browser_id}"))?;
    let folder = kind.plugin_folder();
    if folder.exists() {
        open_folder_in_explorer(&folder).map_err(|e| e.to_string())
    } else if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        open_folder_in_explorer(parent).map_err(|e| e.to_string())
    } else {
        Err("Folder does not exist".to_string())
    }
}

#[tauri::command]
pub fn open_file(path: String) -> Result<(), String> {
    open_file_default(std::path::Path::new(&path)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    reveal_file_in_explorer(std::path::Path::new(&path)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_detail_window(app: AppHandle, id: String, title: Option<String>) -> Result<(), String> {
    open_or_focus_detail_window(&app, &id, title.as_deref())
}

pub fn open_or_focus_detail_window(
    app: &AppHandle,
    id: &str,
    title: Option<&str>,
) -> Result<(), String> {
    let label = format!("detail-{id}");
    if let Some(existing) = app.get_webview_window(&label) {
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(());
    }
    let route = format!("index.html#/detail/{id}");
    let window_title = title
        .map(|t| format!("{t} — MC Download Manager"))
        .unwrap_or_else(|| "Download — MC Download Manager".to_string());
    WebviewWindowBuilder::new(app, &label, WebviewUrl::App(route.into()))
        .title(window_title)
        .inner_size(560.0, 440.0)
        .min_inner_size(460.0, 340.0)
        .resizable(true)
        .center()
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn close_window(window: tauri::WebviewWindow) -> Result<(), String> {
    window.close().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn parse_clipboard_urls(text: String) -> Vec<String> {
    clipboard::url_only_content(&text).unwrap_or_default()
}

#[tauri::command]
pub fn is_video_page_url(url: String) -> bool {
    clipboard::looks_like_video_page(&url)
}

#[tauri::command]
pub fn show_main_window(app: AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

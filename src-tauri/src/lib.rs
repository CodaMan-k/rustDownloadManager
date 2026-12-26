mod commands;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use commands::AppState;
use mcdm_core::bridge::start_server;
use mcdm_core::capture;
use mcdm_core::clipboard;
use mcdm_core::settings::app_data_dir;
use mcdm_core::store::{DownloadStore, StoreEvent};
use mcdm_core::windows_integration::register_native_host;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WindowEvent};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::Mutex;

fn resolve_extension_dir(app: &tauri::App) -> PathBuf {
    if let Ok(res_dir) = app.path().resource_dir() {
        let candidate = res_dir.join("extension");
        if candidate.join("manifest.json").is_file() {
            return candidate;
        }
        // When bundled with `../extension/**/*`, Tauri may place files under `_up_/extension`.
        let up_candidate = res_dir.join("_up_").join("extension");
        if up_candidate.join("manifest.json").is_file() {
            return up_candidate;
        }
    }
    // Dev fallback: relative to CARGO_MANIFEST_DIR.
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../extension");
    if dev.join("manifest.json").is_file() {
        return dev;
    }
    PathBuf::from("extension")
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn start_clipboard_watcher(app: tauri::AppHandle, store: Arc<DownloadStore>) {
    std::thread::spawn(move || {
        let Ok(mut cb) = arboard::Clipboard::new() else {
            return;
        };
        let mut last_text = cb.get_text().unwrap_or_default();
        let mut asked: VecDeque<String> = VecDeque::new();

        loop {
            std::thread::sleep(Duration::from_millis(1000));
            let settings = store.settings();
            if !settings.watch_clipboard {
                continue;
            }
            let Ok(text) = cb.get_text() else {
                continue;
            };
            if text == last_text {
                continue;
            }
            last_text = text.clone();

            let Some(only_urls) = clipboard::url_only_content(&text) else {
                continue;
            };
            let exts = settings.capture_extensions();
            let matched: Vec<String> = only_urls
                .into_iter()
                .filter(|u| capture::matches_url(u, &exts))
                .filter(|u| !asked.iter().any(|seen| seen == u))
                .collect();
            if matched.is_empty() {
                continue;
            }
            for u in &matched {
                asked.push_back(u.clone());
                if asked.len() > 50 {
                    asked.pop_front();
                }
            }
            show_main(&app);
            let _ = app.emit("clipboard-urls", matched);
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let background_launch = std::env::args().any(|a| a == "--background");

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .setup(move |app| {
            let data_dir = app_data_dir();
            let store = DownloadStore::new(data_dir.clone());
            let rt_handle = tauri::async_runtime::block_on(async { tokio::runtime::Handle::current() });
            store.set_runtime_handle(rt_handle);
            store.start_ticker();

            let _ = register_native_host(&data_dir);

            let bundled_ext_dir = resolve_extension_dir(app);
            let port = store.settings().server_port;
            let initial_bridge = tauri::async_runtime::block_on(start_server(store.clone(), port)).ok();

            let state = AppState {
                store: store.clone(),
                bridge: Mutex::new(initial_bridge),
                bundled_ext_dir,
            };
            app.manage(state);

            // Hide main window if launched with --background and setting enabled.
            if background_launch && store.settings().start_minimized_to_tray {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }

            // Build Windows system tray menu.
            let show_item = MenuItem::with_id(app, "show", "Show Window / Pencereyi Göster", true, None::<&str>)?;
            let new_item = MenuItem::with_id(app, "new", "New Download / Yeni İndirme", true, None::<&str>)?;
            let pause_all_item = MenuItem::with_id(app, "pause_all", "Pause All / Tümünü Duraklat", true, None::<&str>)?;
            let resume_all_item = MenuItem::with_id(app, "resume_all", "Resume All / Tümünü Sürdür", true, None::<&str>)?;
            let sep1 = PredefinedMenuItem::separator(app)?;
            let sep2 = PredefinedMenuItem::separator(app)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit / Çıkış", true, None::<&str>)?;
            let tray_menu = Menu::with_items(
                app,
                &[&show_item, &new_item, &sep1, &pause_all_item, &resume_all_item, &sep2, &quit_item],
            )?;

            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))
                .expect("valid tray icon");
            let store_tray = store.clone();
            TrayIconBuilder::with_id("main-tray")
                .icon(tray_icon)
                .tooltip("MC Download Manager")
                .menu(&tray_menu)
                .on_menu_event(move |app, event| match event.id.as_ref() {
                    "show" => show_main(app),
                    "new" => {
                        show_main(app);
                        let _ = app.emit("open-add-modal", ());
                    }
                    "pause_all" => store_tray.pause_all(),
                    "resume_all" => store_tray.resume_all(),
                    "quit" => {
                        store_tray.save_now();
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(win) = app.get_webview_window("main") {
                            if win.is_visible().unwrap_or(false) {
                                let _ = win.hide();
                            } else {
                                show_main(app);
                            }
                        }
                    }
                })
                .build(app)?;

            // Forward store events to frontend windows + notifications + detail popup.
            let handle = app.handle().clone();
            let store_events = store.clone();
            tauri::async_runtime::spawn(async move {
                let mut rx = store_events.subscribe();
                while let Ok(evt) = rx.recv().await {
                    match evt {
                        StoreEvent::Snapshot(snap) => {
                            let _ = handle.emit("downloads-updated", snap);
                        }
                        StoreEvent::DownloadAdded(item) => {
                            if store_events.settings().show_detail_on_start {
                                let _ = commands::open_or_focus_detail_window(
                                    &handle,
                                    &item.id.to_string(),
                                    Some(&item.file_name),
                                );
                            }
                        }
                        StoreEvent::DownloadCompleted(item) => {
                            if store_events.settings().notify_on_complete {
                                let _ = handle
                                    .notification()
                                    .builder()
                                    .title("Download complete")
                                    .body(&item.file_name)
                                    .show();
                            }
                            let _ = handle.emit("download-completed", item);
                        }
                        StoreEvent::DownloadFailed(item) => {
                            let _ = handle.emit("download-failed", item);
                        }
                    }
                }
            });

            start_clipboard_watcher(app.handle().clone(), store);

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    let close_to_tray = window
                        .app_handle()
                        .try_state::<AppState>()
                        .map(|s| s.store.settings().close_to_tray)
                        .unwrap_or(true);
                    if close_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::add_download,
            commands::pause_download,
            commands::resume_download,
            commands::cancel_download,
            commands::remove_download,
            commands::clear_completed,
            commands::pause_all,
            commands::resume_all,
            commands::get_settings,
            commands::update_settings,
            commands::get_tools_status,
            commands::update_ytdlp_cmd,
            commands::get_browsers_status,
            commands::prepare_browser_extension,
            commands::open_browser_extensions_page,
            commands::open_extension_folder,
            commands::open_file,
            commands::reveal_in_explorer,
            commands::open_detail_window,
            commands::close_window,
            commands::parse_clipboard_urls,
            commands::is_video_page_url,
            commands::show_main_window,
        ])
        .run(tauri::generate_context!())
        .expect("error while running MC Download Manager");
}

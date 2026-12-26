#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod format;
mod i18n;
mod theme;
mod tray;
mod views;

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use iced::keyboard::{self, key::Named, Key, Modifiers};
use iced::window;
use iced::{Element, Size, Subscription, Task, Theme};
use mcdm_core::bridge::{start_server, BridgeHandle};
use mcdm_core::capture;
use mcdm_core::clipboard;
use mcdm_core::models::{
    is_valid_http_url, BrowserExtensionStatus, DownloadKind, FileCategory, NewDownloadRequest,
    StoreSnapshot, ToolsStatus,
};
use mcdm_core::settings::{app_data_dir, AppSettings};
use mcdm_core::store::{DownloadStore, StoreEvent};
use mcdm_core::video::{get_ytdlp_version, locate_deno, locate_ffmpeg, locate_ytdlp, update_ytdlp};
use mcdm_core::windows_integration::{
    browsers_status, open_extensions_page, open_file_default, open_folder_in_explorer,
    prepare_extension_files, register_native_host, reveal_file_in_explorer, set_launch_at_login,
    BrowserKind,
};
use tokio::sync::mpsc;
use tray::{init_tray, TrayAction, TrayHandle};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKey {
    All,
    Active,
    Completed,
    Category(FileCategory),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Video,
    Capture,
    Browser,
}

#[derive(Debug, Clone)]
pub enum Modal {
    None,
    AddDownload(AddDraft),
    Settings(SettingsDraft),
    ExtensionWizard,
    ClipboardPrompt { urls: Vec<String>, prefer_video: bool },
}

#[derive(Debug, Clone)]
pub struct AddDraft {
    pub urls_text: String,
    pub kind: DownloadKind,
    pub file_name: String,
    pub directory: String,
    pub segments: u8,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SettingsDraft {
    pub tab: SettingsTab,
    pub settings: AppSettings,
    pub sites_text: String,
    pub port_text: String,
    pub tools: Option<ToolsStatus>,
    pub updating_ytdlp: bool,
    pub tool_message: Option<String>,
}

pub struct App {
    pub store: Arc<DownloadStore>,
    pub bridge: Option<BridgeHandle>,
    pub bundled_ext_dir: PathBuf,
    pub snapshot: StoreSnapshot,
    pub settings: AppSettings,
    pub dark: bool,
    pub filter: FilterKey,
    pub search: String,
    pub selected_id: Option<Uuid>,
    pub modal: Modal,
    pub browsers: Vec<BrowserExtensionStatus>,
    pub wizard_status: Option<String>,
    pub main_window: Option<window::Id>,
    pub detail_windows: BTreeMap<window::Id, Uuid>,
    pub show_log_map: BTreeMap<Uuid, bool>,
    pub tray: Option<TrayHandle>,
    pub clip_rx: mpsc::UnboundedReceiver<Vec<String>>,
    pub store_rx: mpsc::UnboundedReceiver<StoreEvent>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    WindowClosed(window::Id),
    KeyPressed(Key, Modifiers),
    SelectFilter(FilterKey),
    SearchChanged(String),
    ToggleDark,
    SelectRow(Uuid),
    OpenDetail(Uuid),
    Pause(Uuid),
    Resume(Uuid),
    Cancel(Uuid),
    Remove(Uuid),
    OpenFile(PathBuf),
    RevealFile(PathBuf),
    PauseAll,
    ResumeAll,
    ClearDone,
    CloseWindow(window::Id),
    ToggleLog(Uuid),
    ToggleAutoClose(bool),

    // Modals
    OpenAddModal,
    CloseModal,
    AddUrlsChanged(String),
    AddKindChanged(DownloadKind),
    AddFileNameChanged(String),
    AddDirChanged(String),
    AddBrowseDir,
    AddSegmentsChanged(u8),
    AddSubmit,

    OpenSettings,
    SettingsTabChanged(SettingsTab),
    SettingsDirChanged(String),
    SettingsBrowseDir,
    SettingsMaxConcurrentChanged(usize),
    SettingsDefaultSegmentsChanged(u8),
    SettingsLanguageChanged(String),
    SettingsOrganizeToggled(bool),
    SettingsAutoStartToggled(bool),
    SettingsDetailOnStartToggled(bool),
    SettingsWatchClipboardToggled(bool),
    SettingsCloseToTrayToggled(bool),
    SettingsStartMinimizedToggled(bool),
    SettingsLaunchAtLoginToggled(bool),
    SettingsVideoContainerChanged(String),
    SettingsVideoHeightChanged(i32),
    SettingsVideoFormatChanged(String),
    SettingsYtdlpPathChanged(String),
    SettingsToggleCaptureGroup(String, bool),
    SettingsCustomExtChanged(String),
    SettingsPortChanged(String),
    SettingsSitesChanged(String),
    SettingsSave,
    ToolsLoaded(ToolsStatus),
    UpdateYtDlp,
    YtDlpUpdated(Result<String, String>),

    OpenWizard,
    PrepareBrowser(String),
    OpenExtPage(String),
    OpenExtFolder(String),

    ClipboardChoose(DownloadKind),
    ClipboardStopWatching,
}

fn resolve_extension_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("extension");
            if sibling.join("manifest.json").is_file() {
                return sibling;
            }
        }
    }
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../extension");
    if dev.join("manifest.json").is_file() {
        return dev;
    }
    PathBuf::from("extension")
}

fn main_window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(1060.0, 660.0),
        min_size: Some(Size::new(820.0, 500.0)),
        position: window::Position::Centered,
        icon: load_window_icon(),
        exit_on_close_request: false,
        ..Default::default()
    }
}

fn detail_window_settings() -> window::Settings {
    window::Settings {
        size: Size::new(560.0, 440.0),
        min_size: Some(Size::new(460.0, 340.0)),
        position: window::Position::Centered,
        icon: load_window_icon(),
        exit_on_close_request: true,
        ..Default::default()
    }
}

fn load_window_icon() -> Option<window::Icon> {
    let bytes = include_bytes!("../../../assets/icons/32x32.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    window::icon::from_rgba(img.into_raw(), w, h).ok()
}

fn spawn_clipboard_watcher(store: Arc<DownloadStore>, tx: mpsc::UnboundedSender<Vec<String>>) {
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
                .filter(|u| !asked.iter().any(|s| s == u))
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
            let _ = tx.send(matched);
        }
    });
}

fn load_tools(custom: String, data_dir: PathBuf) -> Task<Message> {
    Task::perform(
        async move {
            let ytdlp_path = locate_ytdlp(&custom, &data_dir);
            let ytdlp_version = match &ytdlp_path {
                Some(p) => get_ytdlp_version(p).await,
                None => None,
            };
            ToolsStatus {
                ytdlp_path,
                ytdlp_version,
                ffmpeg_path: locate_ffmpeg(&data_dir),
                deno_path: locate_deno(&data_dir),
            }
        },
        Message::ToolsLoaded,
    )
}

impl App {
    fn boot() -> (Self, Task<Message>) {
        let background = std::env::args().any(|a| a == "--background");
        let data_dir = app_data_dir();
        let store = DownloadStore::new(data_dir.clone());
        store.set_runtime_handle(tokio::runtime::Handle::current());
        store.start_ticker();
        let _ = register_native_host(&data_dir);

        let settings = store.settings();
        let port = settings.server_port;
        let bridge = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(start_server(store.clone(), port)).ok()
        });

        let (store_tx, store_rx) = mpsc::unbounded_channel();
        let mut broadcast_rx = store.subscribe();
        tokio::spawn(async move {
            while let Ok(evt) = broadcast_rx.recv().await {
                if store_tx.send(evt).is_err() {
                    break;
                }
            }
        });

        let (clip_tx, clip_rx) = mpsc::unbounded_channel();
        spawn_clipboard_watcher(store.clone(), clip_tx);

        let (conns, vers) = store.extension_maps();
        let browsers = browsers_status(&conns, &vers);
        let snapshot = store.snapshot();
        let tray = init_tray();

        let (main_window, open_task) = if background && settings.start_minimized_to_tray {
            (None, Task::none())
        } else {
            let (id, task) = window::open(main_window_settings());
            (Some(id), task.discard())
        };

        let app = Self {
            store,
            bridge,
            bundled_ext_dir: resolve_extension_dir(),
            snapshot,
            settings,
            dark: true,
            filter: FilterKey::All,
            search: String::new(),
            selected_id: None,
            modal: Modal::None,
            browsers,
            wizard_status: None,
            main_window,
            detail_windows: BTreeMap::new(),
            show_log_map: BTreeMap::new(),
            tray,
            clip_rx,
            store_rx,
        };
        (app, open_task)
    }

    fn title(&self, win: window::Id) -> String {
        if let Some(item_id) = self.detail_windows.get(&win) {
            if let Some(item) = self.snapshot.items.iter().find(|i| i.id == *item_id) {
                return format!("{} - rustDownloadManager", item.file_name);
            }
            return "Download - rustDownloadManager".to_string();
        }
        "rustDownloadManager".to_string()
    }

    fn theme(&self, _win: window::Id) -> Theme {
        theme::iced_theme(self.dark)
    }

    fn subscription(&self) -> Subscription<Message> {
        let tick = iced::time::every(Duration::from_millis(200)).map(|_| Message::Tick);
        let closed = window::close_events().map(Message::WindowClosed);
        let keys = keyboard::listen().filter_map(|ev| match ev {
            keyboard::Event::KeyPressed { key, modifiers, .. } => {
                Some(Message::KeyPressed(key, modifiers))
            }
            _ => None,
        });
        Subscription::batch([tick, closed, keys])
    }

    fn ensure_main_window(&mut self) -> Task<Message> {
        if let Some(id) = self.main_window {
            window::gain_focus(id)
        } else {
            let (id, task) = window::open(main_window_settings());
            self.main_window = Some(id);
            task.discard()
        }
    }

    fn open_detail_window(&mut self, item_id: Uuid) -> Task<Message> {
        if let Some((&win_id, _)) = self.detail_windows.iter().find(|(_, id)| **id == item_id) {
            return window::gain_focus(win_id);
        }
        let (win_id, task) = window::open(detail_window_settings());
        self.detail_windows.insert(win_id, item_id);
        if self
            .snapshot
            .items
            .iter()
            .find(|i| i.id == item_id)
            .map(|i| i.kind == DownloadKind::Video)
            .unwrap_or(false)
        {
            self.show_log_map.insert(item_id, true);
        }
        task.discard()
    }

    fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::Tick => {
                let mut tasks = Vec::new();
                while let Ok(evt) = self.store_rx.try_recv() {
                    match evt {
                        StoreEvent::Snapshot(snap) => {
                            self.snapshot = snap;
                            if matches!(self.modal, Modal::ExtensionWizard) {
                                let (c, v) = self.store.extension_maps();
                                self.browsers = browsers_status(&c, &v);
                            }
                        }
                        StoreEvent::DownloadAdded(item) => {
                            if self.settings.show_detail_on_start {
                                tasks.push(self.open_detail_window(item.id));
                            }
                        }
                        StoreEvent::DownloadCompleted(item) => {
                            if self.settings.auto_close_detail {
                                if let Some((&win_id, _)) =
                                    self.detail_windows.iter().find(|(_, id)| **id == item.id)
                                {
                                    self.detail_windows.remove(&win_id);
                                    tasks.push(window::close(win_id));
                                }
                            }
                        }
                        StoreEvent::DownloadFailed(_) => {}
                    }
                }

                while let Ok(urls) = self.clip_rx.try_recv() {
                    if !urls.is_empty() {
                        let prefer_video = urls.iter().all(|u| clipboard::looks_like_video_page(u));
                        self.modal = Modal::ClipboardPrompt { urls, prefer_video };
                        tasks.push(self.ensure_main_window());
                    }
                }

                let mut tray_actions = Vec::new();
                if let Some(tray) = self.tray.as_mut() {
                    while let Some(action) = tray.try_recv() {
                        tray_actions.push(action);
                    }
                }
                for action in tray_actions {
                    match action {
                        TrayAction::ShowMain => tasks.push(self.ensure_main_window()),
                        TrayAction::ToggleMain => {
                            if let Some(id) = self.main_window.take() {
                                tasks.push(window::close(id));
                            } else {
                                tasks.push(self.ensure_main_window());
                            }
                        }
                        TrayAction::NewDownload => {
                            tasks.push(self.ensure_main_window());
                            self.open_add_modal();
                        }
                        TrayAction::PauseAll => self.store.pause_all(),
                        TrayAction::ResumeAll => self.store.resume_all(),
                        TrayAction::Quit => {
                            self.store.save_now();
                            return iced::exit();
                        }
                    }
                }

                Task::batch(tasks)
            }

            Message::WindowClosed(win_id) => {
                if self.detail_windows.remove(&win_id).is_some() {
                    return Task::none();
                }
                if self.main_window == Some(win_id) {
                    self.main_window = None;
                    if !self.settings.close_to_tray {
                        self.store.save_now();
                        return iced::exit();
                    }
                }
                Task::none()
            }

            Message::KeyPressed(key, mods) => {
                if mods.command() {
                    if let Key::Character(c) = key {
                        if c.eq_ignore_ascii_case("v") && matches!(self.modal, Modal::None) {
                            if let Ok(mut cb) = arboard::Clipboard::new() {
                                if let Ok(text) = cb.get_text() {
                                    if let Some(urls) = clipboard::url_only_content(&text) {
                                        let prefer_video = urls
                                            .iter()
                                            .all(|u| clipboard::looks_like_video_page(u));
                                        self.modal = Modal::ClipboardPrompt { urls, prefer_video };
                                    }
                                }
                            }
                        }
                    }
                } else if key == Key::Named(Named::Escape) && !matches!(self.modal, Modal::None) {
                    self.modal = Modal::None;
                }
                Task::none()
            }

            Message::SelectFilter(f) => {
                self.filter = f;
                Task::none()
            }
            Message::SearchChanged(s) => {
                self.search = s;
                Task::none()
            }
            Message::ToggleDark => {
                self.dark = !self.dark;
                Task::none()
            }
            Message::SelectRow(id) => {
                self.selected_id = Some(id);
                Task::none()
            }
            Message::OpenDetail(id) => self.open_detail_window(id),
            Message::Pause(id) => {
                self.store.pause(id);
                Task::none()
            }
            Message::Resume(id) => {
                self.store.resume(id);
                Task::none()
            }
            Message::Cancel(id) => {
                self.store.cancel(id);
                Task::none()
            }
            Message::Remove(id) => {
                self.store.remove(id, false);
                if let Some((&win_id, _)) = self.detail_windows.iter().find(|(_, i)| **i == id) {
                    self.detail_windows.remove(&win_id);
                    return window::close(win_id);
                }
                Task::none()
            }
            Message::OpenFile(path) => {
                let _ = open_file_default(&path);
                Task::none()
            }
            Message::RevealFile(path) => {
                let _ = reveal_file_in_explorer(&path);
                Task::none()
            }
            Message::PauseAll => {
                self.store.pause_all();
                Task::none()
            }
            Message::ResumeAll => {
                self.store.resume_all();
                Task::none()
            }
            Message::ClearDone => {
                self.store.clear_completed();
                Task::none()
            }
            Message::CloseWindow(win_id) => {
                self.detail_windows.remove(&win_id);
                if self.main_window == Some(win_id) {
                    self.main_window = None;
                }
                window::close(win_id)
            }
            Message::ToggleLog(id) => {
                let entry = self.show_log_map.entry(id).or_insert(false);
                *entry = !*entry;
                Task::none()
            }
            Message::ToggleAutoClose(val) => {
                let mut next = self.settings.clone();
                next.auto_close_detail = val;
                self.settings = self.store.update_settings(next);
                Task::none()
            }

            // Add Download modal
            Message::OpenAddModal => {
                self.open_add_modal();
                Task::none()
            }
            Message::CloseModal => {
                self.modal = Modal::None;
                Task::none()
            }
            Message::AddUrlsChanged(s) => {
                if let Modal::AddDownload(d) = &mut self.modal {
                    d.urls_text = s;
                }
                Task::none()
            }
            Message::AddKindChanged(k) => {
                if let Modal::AddDownload(d) = &mut self.modal {
                    d.kind = k;
                }
                Task::none()
            }
            Message::AddFileNameChanged(s) => {
                if let Modal::AddDownload(d) = &mut self.modal {
                    d.file_name = s;
                }
                Task::none()
            }
            Message::AddDirChanged(s) => {
                if let Modal::AddDownload(d) = &mut self.modal {
                    d.directory = s;
                }
                Task::none()
            }
            Message::AddBrowseDir => {
                if let Modal::AddDownload(d) = &mut self.modal {
                    if let Some(dir) = rfd::FileDialog::new()
                        .set_directory(&d.directory)
                        .pick_folder()
                    {
                        d.directory = dir.to_string_lossy().to_string();
                    }
                }
                Task::none()
            }
            Message::AddSegmentsChanged(n) => {
                if let Modal::AddDownload(d) = &mut self.modal {
                    d.segments = n.clamp(1, 16);
                }
                Task::none()
            }
            Message::AddSubmit => {
                let draft = match &self.modal {
                    Modal::AddDownload(d) => d.clone(),
                    _ => return Task::none(),
                };
                let urls: Vec<String> = draft
                    .urls_text
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(String::from)
                    .collect();
                if urls.is_empty() || !urls.iter().all(|u| is_valid_http_url(u)) {
                    if let Modal::AddDownload(d) = &mut self.modal {
                        d.error = Some("Enter valid http:// or https:// URL(s).".into());
                    }
                    return Task::none();
                }
                let file_name = if urls.len() == 1 && !draft.file_name.trim().is_empty() {
                    Some(draft.file_name.trim().to_string())
                } else {
                    None
                };
                let dir = if draft.directory.trim().is_empty() {
                    None
                } else {
                    Some(PathBuf::from(draft.directory.trim()))
                };
                for url in urls {
                    self.store.add(NewDownloadRequest {
                        url,
                        file_name: file_name.clone(),
                        directory: dir.clone(),
                        referer: None,
                        user_agent: None,
                        cookie_header: None,
                        cookies: None,
                        extra_headers: Default::default(),
                        kind: draft.kind,
                        segments: if draft.kind == DownloadKind::File {
                            Some(draft.segments)
                        } else {
                            None
                        },
                        source_browser: None,
                    });
                }
                self.modal = Modal::None;
                Task::none()
            }

            // Settings modal
            Message::OpenSettings => {
                let s = self.store.settings();
                let custom = s.ytdlp_path.clone();
                let port_text = s.server_port.to_string();
                let sites_text = s.browser_only_sites.join("\n");
                self.modal = Modal::Settings(SettingsDraft {
                    tab: SettingsTab::General,
                    settings: s,
                    sites_text,
                    port_text,
                    tools: None,
                    updating_ytdlp: false,
                    tool_message: None,
                });
                load_tools(custom, self.store.data_dir().to_path_buf())
            }
            Message::SettingsTabChanged(t) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.tab = t;
                }
                Task::none()
            }
            Message::SettingsDirChanged(s) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.download_directory = PathBuf::from(s);
                }
                Task::none()
            }
            Message::SettingsBrowseDir => {
                if let Modal::Settings(d) = &mut self.modal {
                    if let Some(dir) = rfd::FileDialog::new()
                        .set_directory(&d.settings.download_directory)
                        .pick_folder()
                    {
                        d.settings.download_directory = dir;
                    }
                }
                Task::none()
            }
            Message::SettingsMaxConcurrentChanged(n) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.max_concurrent_downloads = n;
                }
                Task::none()
            }
            Message::SettingsDefaultSegmentsChanged(n) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.default_segments = n;
                }
                Task::none()
            }
            Message::SettingsLanguageChanged(lang) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.language = lang;
                }
                Task::none()
            }
            Message::SettingsOrganizeToggled(v) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.organize_by_category = v;
                }
                Task::none()
            }
            Message::SettingsAutoStartToggled(v) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.auto_start = v;
                }
                Task::none()
            }
            Message::SettingsDetailOnStartToggled(v) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.show_detail_on_start = v;
                }
                Task::none()
            }
            Message::SettingsWatchClipboardToggled(v) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.watch_clipboard = v;
                }
                Task::none()
            }
            Message::SettingsCloseToTrayToggled(v) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.close_to_tray = v;
                }
                Task::none()
            }
            Message::SettingsStartMinimizedToggled(v) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.start_minimized_to_tray = v;
                }
                Task::none()
            }
            Message::SettingsLaunchAtLoginToggled(v) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.launch_at_login = v;
                }
                Task::none()
            }
            Message::SettingsVideoContainerChanged(c) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.video_container = c;
                }
                Task::none()
            }
            Message::SettingsVideoHeightChanged(h) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.video_max_height = h;
                }
                Task::none()
            }
            Message::SettingsVideoFormatChanged(f) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.video_format = f;
                }
                Task::none()
            }
            Message::SettingsYtdlpPathChanged(p) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.ytdlp_path = p;
                }
                Task::none()
            }
            Message::SettingsToggleCaptureGroup(id, on) => {
                if let Modal::Settings(d) = &mut self.modal {
                    if on {
                        d.settings.capture_group_ids.insert(id);
                    } else {
                        d.settings.capture_group_ids.remove(&id);
                    }
                }
                Task::none()
            }
            Message::SettingsCustomExtChanged(s) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.custom_extensions = s;
                }
                Task::none()
            }
            Message::SettingsPortChanged(s) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.port_text = s;
                }
                Task::none()
            }
            Message::SettingsSitesChanged(s) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.sites_text = s;
                }
                Task::none()
            }
            Message::SettingsSave => {
                if let Modal::Settings(d) = self.modal.clone() {
                    let prev = self.settings.clone();
                    let mut next = d.settings;
                    if let Ok(port) = d.port_text.trim().parse::<u16>() {
                        next.server_port = port;
                    }
                    next.browser_only_sites = d
                        .sites_text
                        .lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .map(String::from)
                        .collect();
                    let saved = self.store.update_settings(next);
                    if prev.launch_at_login != saved.launch_at_login {
                        let _ = set_launch_at_login(saved.launch_at_login);
                    }
                    if prev.server_port != saved.server_port {
                        if let Some(old) = self.bridge.take() {
                            old.stop();
                        }
                        self.bridge = tokio::task::block_in_place(|| {
                            tokio::runtime::Handle::current()
                                .block_on(start_server(self.store.clone(), saved.server_port))
                                .ok()
                        });
                    }
                    self.settings = saved;
                    self.snapshot = self.store.snapshot();
                    self.modal = Modal::None;
                }
                Task::none()
            }
            Message::ToolsLoaded(tools) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.tools = Some(tools);
                }
                Task::none()
            }
            Message::UpdateYtDlp => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.updating_ytdlp = true;
                    d.tool_message = None;
                }
                let data_dir = self.store.data_dir().to_path_buf();
                Task::perform(
                    async move { update_ytdlp(&data_dir).await },
                    Message::YtDlpUpdated,
                )
            }
            Message::YtDlpUpdated(res) => {
                let custom = if let Modal::Settings(d) = &mut self.modal {
                    d.updating_ytdlp = false;
                    match res {
                        Ok(v) => d.tool_message = Some(format!("yt-dlp {v}")),
                        Err(e) => d.tool_message = Some(e),
                    }
                    d.settings.ytdlp_path.clone()
                } else {
                    return Task::none();
                };
                load_tools(custom, self.store.data_dir().to_path_buf())
            }

            // Extension Wizard
            Message::OpenWizard => {
                let (c, v) = self.store.extension_maps();
                self.browsers = browsers_status(&c, &v);
                self.wizard_status = None;
                self.modal = Modal::ExtensionWizard;
                Task::none()
            }
            Message::PrepareBrowser(id) => {
                if let Some(kind) = BrowserKind::from_id(&id) {
                    match prepare_extension_files(
                        kind,
                        &self.bundled_ext_dir,
                        self.store.data_dir(),
                    ) {
                        Ok(path) => {
                            self.wizard_status =
                                Some(format!("{}: {}", kind.display_name(), path.display()));
                        }
                        Err(e) => {
                            self.wizard_status = Some(e.to_string());
                        }
                    }
                    let (c, v) = self.store.extension_maps();
                    self.browsers = browsers_status(&c, &v);
                }
                Task::none()
            }
            Message::OpenExtPage(id) => {
                if let Some(kind) = BrowserKind::from_id(&id) {
                    let _ = open_extensions_page(kind);
                }
                Task::none()
            }
            Message::OpenExtFolder(id) => {
                if let Some(kind) = BrowserKind::from_id(&id) {
                    let folder = kind.plugin_folder();
                    if folder.exists() {
                        let _ = open_folder_in_explorer(&folder);
                    } else if let Some(parent) = folder.parent() {
                        let _ = std::fs::create_dir_all(parent);
                        let _ = open_folder_in_explorer(parent);
                    }
                }
                Task::none()
            }

            // Clipboard prompt
            Message::ClipboardChoose(kind) => {
                if let Modal::ClipboardPrompt { urls, .. } = std::mem::replace(&mut self.modal, Modal::None) {
                    for url in urls {
                        self.store.add(NewDownloadRequest {
                            url,
                            file_name: None,
                            directory: None,
                            referer: None,
                            user_agent: None,
                            cookie_header: None,
                            cookies: None,
                            extra_headers: Default::default(),
                            kind,
                            segments: None,
                            source_browser: None,
                        });
                    }
                }
                Task::none()
            }
            Message::ClipboardStopWatching => {
                let mut next = self.settings.clone();
                next.watch_clipboard = false;
                self.settings = self.store.update_settings(next);
                Task::none()
            }
        }
    }

    fn open_add_modal(&mut self) {
        self.modal = Modal::AddDownload(AddDraft {
            urls_text: String::new(),
            kind: DownloadKind::File,
            file_name: String::new(),
            directory: self.settings.download_directory.to_string_lossy().to_string(),
            segments: self.settings.default_segments,
            error: None,
        });
    }

    fn view(&self, win: window::Id) -> Element<'_, Message> {
        if let Some(item_id) = self.detail_windows.get(&win) {
            return views::detail_view(self, win, *item_id);
        }
        views::main_view(self)
    }
}

fn main() -> iced::Result {
    iced::daemon(App::boot, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .run()
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod format;
mod i18n;
mod theme;
mod tray;
mod views;

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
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
    open_url_in_browser, prepare_extension_files, register_native_host, reveal_file_in_explorer,
    set_launch_at_login, BrowserKind,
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
    ClipboardPrompt {
        urls: Vec<String>,
        prefer_video: bool,
        stop_watching: bool,
    },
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
    pub new_site_input: String,
    pub port_text: String,
    pub tools: Option<ToolsStatus>,
    pub updating_ytdlp: bool,
    pub tool_message: Option<String>,
}

const SINGLE_INSTANCE_ADDR: &str = "127.0.0.1:48214";

static WAKE_RX: std::sync::OnceLock<Mutex<mpsc::UnboundedReceiver<()>>> = std::sync::OnceLock::new();

/// Atomically claims the single-instance loopback socket.
/// If another instance is already running, asks it to focus/show its main window and returns `false`.
fn acquire_single_instance(addr: &str) -> bool {
    match TcpListener::bind(addr) {
        Ok(listener) => {
            let (tx, rx) = mpsc::unbounded_channel();
            let _ = WAKE_RX.set(Mutex::new(rx));
            std::thread::spawn(move || {
                for incoming in listener.incoming().flatten() {
                    handle_wake_stream(incoming, &tx);
                }
            });
            true
        }
        Err(_) => {
            notify_existing_instance(addr);
            false
        }
    }
}

fn handle_wake_stream(mut stream: TcpStream, tx: &mpsc::UnboundedSender<()>) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 32];
    if let Ok(n) = stream.read(&mut buf) {
        if buf[..n].starts_with(b"SHOW") {
            let _ = tx.send(());
            let _ = stream.write_all(b"OK\n");
            let _ = stream.flush();
        }
    }
}

fn notify_existing_instance(addr: &str) -> bool {
    let Ok(sock_addr) = addr.parse() else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&sock_addr, Duration::from_millis(500)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    if stream.write_all(b"SHOW\n").is_err() {
        return false;
    }
    let _ = stream.flush();
    let mut resp = [0u8; 16];
    matches!(stream.read(&mut resp), Ok(n) if resp[..n].starts_with(b"OK"))
}

#[derive(Debug, Clone)]
pub struct ConfirmDraft {
    pub file_name: String,
    pub directory: String,
    pub segments: u8,
    pub dont_ask_again: bool,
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
    pub confirm_drafts: BTreeMap<Uuid, ConfirmDraft>,
    pub show_log_map: BTreeMap<Uuid, bool>,
    pub tray: Option<TrayHandle>,
    pub clip_rx: mpsc::UnboundedReceiver<Vec<String>>,
    pub store_rx: mpsc::UnboundedReceiver<StoreEvent>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    WindowCloseRequested(window::Id),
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

    // Pre-download confirmation (FDM / MC Download Manager style)
    ConfirmFileNameChanged(Uuid, String),
    ConfirmDirChanged(Uuid, String),
    ConfirmBrowseDir(Uuid),
    ConfirmUseDefaultDir(Uuid),
    ConfirmSegmentsChanged(Uuid, u8),
    ConfirmDontAskToggled(Uuid, bool),
    ConfirmStart(Uuid, window::Id),
    ConfirmLater(Uuid, window::Id),
    ConfirmCancel(Uuid, window::Id),
    HandOffToBrowser(Uuid, window::Id),
    ExcludeSiteAndHandOff(Uuid, window::Id),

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
    SettingsAskBeforeToggled(bool),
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
    SettingsNewSiteChanged(String),
    SettingsAddSite,
    SettingsRemoveSite(String),
    SettingsSave,
    ToolsLoaded(ToolsStatus),
    UpdateYtDlp,
    YtDlpUpdated(Result<String, String>),

    OpenWizard,
    PrepareBrowser(String),
    OpenExtPage(String),
    OpenExtFolder(String),

    ClipboardChoose(DownloadKind),
    ClipboardToggleStopWatching(bool),
    ClipboardIgnore,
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
        exit_on_close_request: false,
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
            confirm_drafts: BTreeMap::new(),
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
                if item.state == mcdm_core::models::DownloadState::Queued && item.received_bytes == 0 {
                    return format!("Confirm Download - {} - rustDownloadManager", item.file_name);
                }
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
        let close_req = window::close_requests().map(Message::WindowCloseRequested);
        let closed = window::close_events().map(Message::WindowClosed);
        let keys = keyboard::listen().filter_map(|ev| match ev {
            keyboard::Event::KeyPressed { key, modifiers, .. } => {
                Some(Message::KeyPressed(key, modifiers))
            }
            _ => None,
        });
        Subscription::batch([tick, close_req, closed, keys])
    }

    fn ensure_main_window(&mut self) -> Task<Message> {
        if let Some(id) = self.main_window {
            Task::batch([window::minimize(id, false), window::gain_focus(id)])
        } else {
            let (id, task) = window::open(main_window_settings());
            self.main_window = Some(id);
            task.discard()
        }
    }

    fn ensure_confirm_draft(&mut self, item_id: Uuid) {
        if self.confirm_drafts.contains_key(&item_id) {
            return;
        }
        if let Some(item) = self.snapshot.items.iter().find(|i| i.id == item_id) {
            let seg = if item.requested_segments > 0 {
                item.requested_segments
            } else {
                self.settings.default_segments
            };
            let dir = if item.directory.as_os_str().is_empty() {
                self.settings.download_directory.clone()
            } else {
                item.directory.clone()
            };
            self.confirm_drafts.insert(
                item_id,
                ConfirmDraft {
                    file_name: item.file_name.clone(),
                    directory: dir.to_string_lossy().to_string(),
                    segments: seg,
                    dont_ask_again: false,
                },
            );
        }
    }

    fn open_detail_window(&mut self, item_id: Uuid) -> Task<Message> {
        self.ensure_confirm_draft(item_id);
        if let Some((&win_id, _)) = self.detail_windows.iter().find(|(_, id)| **id == item_id) {
            return Task::batch([window::minimize(win_id, false), window::gain_focus(win_id)]);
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
                            let is_pending = item.state == mcdm_core::models::DownloadState::Queued
                                && item.received_bytes == 0;
                            if (self.settings.ask_before_download && is_pending)
                                || self.settings.show_detail_on_start
                            {
                                self.snapshot = self.store.snapshot();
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
                        self.modal = Modal::ClipboardPrompt {
                            urls,
                            prefer_video,
                            stop_watching: false,
                        };
                        tasks.push(self.ensure_main_window());
                    }
                }

                // Second launch from Start Menu / shortcut wakes the existing instance.
                let mut should_show = false;
                if let Some(rx_mutex) = WAKE_RX.get() {
                    if let Ok(mut rx) = rx_mutex.try_lock() {
                        while rx.try_recv().is_ok() {
                            should_show = true;
                        }
                    }
                }
                if should_show {
                    tasks.push(self.ensure_main_window());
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

            Message::WindowCloseRequested(win_id) => self.handle_window_close(win_id),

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
                                        self.modal = Modal::ClipboardPrompt {
                                            urls,
                                            prefer_video,
                                            stop_watching: false,
                                        };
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
                self.snapshot = self.store.snapshot();
                Task::none()
            }
            Message::Resume(id) => {
                self.store.resume(id);
                self.snapshot = self.store.snapshot();
                Task::none()
            }
            Message::Cancel(id) => {
                self.store.cancel(id);
                self.snapshot = self.store.snapshot();
                Task::none()
            }
            Message::Remove(id) => {
                self.store.remove(id, false);
                self.snapshot = self.store.snapshot();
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
                self.snapshot = self.store.snapshot();
                Task::none()
            }
            Message::ResumeAll => {
                self.store.resume_all();
                self.snapshot = self.store.snapshot();
                Task::none()
            }
            Message::ClearDone => {
                self.store.clear_completed();
                self.snapshot = self.store.snapshot();
                Task::none()
            }
            Message::CloseWindow(win_id) => self.handle_window_close(win_id),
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

            // Pre-download confirmation (FDM / MC Download Manager style)
            Message::ConfirmFileNameChanged(id, s) => {
                self.ensure_confirm_draft(id);
                if let Some(draft) = self.confirm_drafts.get_mut(&id) {
                    draft.file_name = s;
                }
                Task::none()
            }
            Message::ConfirmDirChanged(id, s) => {
                self.ensure_confirm_draft(id);
                if let Some(draft) = self.confirm_drafts.get_mut(&id) {
                    draft.directory = s;
                }
                Task::none()
            }
            Message::ConfirmBrowseDir(id) => {
                self.ensure_confirm_draft(id);
                let fallback = self.settings.download_directory.clone();
                if let Some(draft) = self.confirm_drafts.get_mut(&id) {
                    let start_dir = if draft.directory.trim().is_empty() {
                        fallback
                    } else {
                        PathBuf::from(&draft.directory)
                    };
                    if let Some(dir) = rfd::FileDialog::new()
                        .set_directory(&start_dir)
                        .pick_folder()
                    {
                        draft.directory = dir.to_string_lossy().to_string();
                    }
                }
                Task::none()
            }
            Message::ConfirmUseDefaultDir(id) => {
                self.ensure_confirm_draft(id);
                if let Some(draft) = self.confirm_drafts.get_mut(&id) {
                    draft.directory = self.settings.download_directory.to_string_lossy().to_string();
                }
                Task::none()
            }
            Message::ConfirmSegmentsChanged(id, seg) => {
                self.ensure_confirm_draft(id);
                if let Some(draft) = self.confirm_drafts.get_mut(&id) {
                    draft.segments = seg.clamp(1, 16);
                }
                Task::none()
            }
            Message::ConfirmDontAskToggled(id, on) => {
                self.ensure_confirm_draft(id);
                if let Some(draft) = self.confirm_drafts.get_mut(&id) {
                    draft.dont_ask_again = on;
                }
                Task::none()
            }
            Message::ConfirmStart(id, _win_id) => {
                let draft = self.confirm_drafts.remove(&id);
                if let Some(d) = &draft {
                    if d.dont_ask_again {
                        let mut next = self.settings.clone();
                        next.ask_before_download = false;
                        self.settings = self.store.update_settings(next);
                    }
                }
                let (file_name, dir, seg) = match draft {
                    Some(d) => (
                        Some(d.file_name),
                        Some(PathBuf::from(d.directory)),
                        Some(d.segments),
                    ),
                    None => (None, None, None),
                };
                self.store.start_pending(id, file_name, dir, seg);
                self.snapshot = self.store.snapshot();
                Task::none()
            }
            Message::ConfirmLater(id, win_id) => {
                if let Some(d) = self.confirm_drafts.remove(&id) {
                    if d.dont_ask_again {
                        let mut next = self.settings.clone();
                        next.ask_before_download = false;
                        self.settings = self.store.update_settings(next);
                    }
                }
                self.detail_windows.remove(&win_id);
                window::close(win_id)
            }
            Message::ConfirmCancel(id, win_id) => {
                if let Some(d) = self.confirm_drafts.remove(&id) {
                    if d.dont_ask_again {
                        let mut next = self.settings.clone();
                        next.ask_before_download = false;
                        self.settings = self.store.update_settings(next);
                    }
                }
                self.store.remove(id, false);
                self.snapshot = self.store.snapshot();
                self.detail_windows.remove(&win_id);
                window::close(win_id)
            }
            Message::HandOffToBrowser(id, win_id) => {
                self.hand_off_item(id, win_id, false, !cfg!(test))
            }
            Message::ExcludeSiteAndHandOff(id, win_id) => {
                self.hand_off_item(id, win_id, true, !cfg!(test))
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
                    .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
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
                    self.store.add_with_start(
                        NewDownloadRequest {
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
                        },
                        self.settings.auto_start,
                    );
                }
                self.snapshot = self.store.snapshot();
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
                    new_site_input: String::new(),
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
            Message::SettingsAskBeforeToggled(v) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.ask_before_download = v;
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
            Message::SettingsNewSiteChanged(s) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.new_site_input = s;
                }
                Task::none()
            }
            Message::SettingsAddSite => {
                if let Modal::Settings(d) = &mut self.modal {
                    let raw = d.new_site_input.trim().to_string();
                    if mcdm_core::settings::site_key(&raw).is_some() {
                        d.settings.set_browser_only(&raw, true);
                        d.sites_text = d.settings.browser_only_sites.join("\n");
                        d.new_site_input.clear();
                    }
                }
                Task::none()
            }
            Message::SettingsRemoveSite(host) => {
                if let Modal::Settings(d) = &mut self.modal {
                    d.settings.set_browser_only(&host, false);
                    d.sites_text = d.settings.browser_only_sites.join("\n");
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
                    let pending_site = d.new_site_input.trim();
                    if !pending_site.is_empty() {
                        next.set_browser_only(pending_site, true);
                    }
                    let from_text: Vec<String> = d
                        .sites_text
                        .split(|c: char| c == '\n' || c == '\r' || c == ',' || c == ';' || c == ' ')
                        .map(str::trim)
                        .filter(|l| !l.is_empty())
                        .map(String::from)
                        .collect();
                    if !from_text.is_empty() && next.browser_only_sites != from_text {
                        for s in from_text {
                            next.set_browser_only(&s, true);
                        }
                    }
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
                    if prev.download_directory != saved.download_directory {
                        let new_dir = saved.download_directory.to_string_lossy().to_string();
                        let old_dir = prev.download_directory.to_string_lossy().to_string();
                        for draft in self.confirm_drafts.values_mut() {
                            if draft.directory.trim().is_empty() || draft.directory == old_dir {
                                draft.directory = new_dir.clone();
                            }
                        }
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
                if let Modal::ClipboardPrompt {
                    urls,
                    stop_watching,
                    ..
                } = std::mem::replace(&mut self.modal, Modal::None)
                {
                    if stop_watching {
                        let mut next = self.settings.clone();
                        next.watch_clipboard = false;
                        self.settings = self.store.update_settings(next);
                    }
                    for url in urls {
                        self.store.add_with_start(
                            NewDownloadRequest {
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
                            },
                            self.settings.auto_start,
                        );
                    }
                    self.snapshot = self.store.snapshot();
                }
                Task::none()
            }
            Message::ClipboardToggleStopWatching(on) => {
                if let Modal::ClipboardPrompt { stop_watching, .. } = &mut self.modal {
                    *stop_watching = on;
                }
                Task::none()
            }
            Message::ClipboardIgnore => {
                if let Modal::ClipboardPrompt { stop_watching, .. } =
                    std::mem::replace(&mut self.modal, Modal::None)
                {
                    if stop_watching {
                        let mut next = self.settings.clone();
                        next.watch_clipboard = false;
                        self.settings = self.store.update_settings(next);
                    }
                }
                Task::none()
            }
        }
    }

    fn hand_off_item(
        &mut self,
        id: Uuid,
        win_id: window::Id,
        exclude_permanently: bool,
        launch_browser: bool,
    ) -> Task<Message> {
        let url = self
            .snapshot
            .items
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.url.clone());
        if let Some(url) = url {
            self.store.bypass_host_temporarily(&url, 10);
            if exclude_permanently {
                self.store.set_browser_only_site(&url, true);
                self.settings = self.store.settings();
            }
            if launch_browser {
                let _ = open_url_in_browser(&url);
            }
        }
        self.confirm_drafts.remove(&id);
        self.store.remove(id, false);
        self.snapshot = self.store.snapshot();
        self.detail_windows.remove(&win_id);
        window::close(win_id)
    }

    fn handle_window_close(&mut self, win_id: window::Id) -> Task<Message> {
        if self.detail_windows.remove(&win_id).is_some() {
            return window::close(win_id);
        }
        if self.main_window == Some(win_id) {
            self.main_window = None;
            if self.settings.close_to_tray {
                return window::close(win_id);
            }
            self.store.save_now();
            return iced::exit();
        }
        window::close(win_id)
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
    // Allow launching with `--background` or normal Start Menu launch; either way,
    // if an instance already runs, bring it to front and exit cleanly.
    if !acquire_single_instance(SINGLE_INSTANCE_ADDR) {
        return Ok(());
    }
    iced::daemon(App::boot, App::update, App::view)
        .title(App::title)
        .theme(App::theme)
        .subscription(App::subscription)
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcdm_core::models::DownloadState;

    fn make_test_app() -> (tempfile::TempDir, App) {
        let tmp = tempfile::tempdir().unwrap();
        let store = DownloadStore::new(tmp.path().to_path_buf());
        let mut settings = store.settings();
        settings.auto_start = false; // prevent network calls in unit tests
        settings.show_detail_on_start = false;
        let settings = store.update_settings(settings);
        let (_clip_tx, clip_rx) = mpsc::unbounded_channel();
        let (_store_tx, store_rx) = mpsc::unbounded_channel();
        let snapshot = store.snapshot();
        let main_win = window::Id::unique();
        let app = App {
            store,
            bridge: None,
            bundled_ext_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../extension"),
            snapshot,
            settings,
            dark: true,
            filter: FilterKey::All,
            search: String::new(),
            selected_id: None,
            modal: Modal::None,
            browsers: Vec::new(),
            wizard_status: None,
            main_window: Some(main_win),
            detail_windows: BTreeMap::new(),
            confirm_drafts: BTreeMap::new(),
            show_log_map: BTreeMap::new(),
            tray: None,
            clip_rx,
            store_rx,
        };
        (tmp, app)
    }

    #[test]
    fn window_close_buttons_behave_properly() {
        let (_tmp, mut app) = make_test_app();
        let main_id = app.main_window.unwrap();
        let detail_id = window::Id::unique();
        let item_id = Uuid::new_v4();
        app.detail_windows.insert(detail_id, item_id);

        // Closing detail window must ONLY remove detail window, keeping main window alive.
        let _ = app.update(Message::WindowCloseRequested(detail_id));
        assert!(app.detail_windows.is_empty());
        assert_eq!(app.main_window, Some(main_id));

        // Closing main window with close_to_tray=true clears main_window (hides to tray).
        app.settings.close_to_tray = true;
        let _ = app.update(Message::WindowCloseRequested(main_id));
        assert!(app.main_window.is_none());

        // CloseWindow button works identically for detail windows.
        let detail_id2 = window::Id::unique();
        app.detail_windows.insert(detail_id2, item_id);
        let _ = app.update(Message::CloseWindow(detail_id2));
        assert!(app.detail_windows.is_empty());
    }

    #[tokio::test]
    async fn add_pause_resume_cancel_remove_and_bulk_buttons() {
        let (_tmp, mut app) = make_test_app();
        app.store.set_runtime_handle(tokio::runtime::Handle::current());

        // Open Add modal & reject invalid URL.
        let _ = app.update(Message::OpenAddModal);
        assert!(matches!(app.modal, Modal::AddDownload(_)));
        let _ = app.update(Message::AddUrlsChanged("not-a-url".into()));
        let _ = app.update(Message::AddSubmit);
        assert!(matches!(app.modal, Modal::AddDownload(ref d) if d.error.is_some()));

        // Valid multi-URL batch submission with custom segments & kind toggle.
        let _ = app.update(Message::AddKindChanged(DownloadKind::File));
        let _ = app.update(Message::AddSegmentsChanged(12));
        let _ = app.update(Message::AddUrlsChanged(
            "https://example.com/a.zip https://example.com/b.exe".into(),
        ));
        let _ = app.update(Message::AddSubmit);
        assert!(matches!(app.modal, Modal::None));
        assert_eq!(app.snapshot.items.len(), 2);

        let id_a = app.snapshot.items[0].id;
        let id_b = app.snapshot.items[1].id;

        // Pause, Resume, PauseAll, Cancel, ClearDone, Remove.
        let _ = app.update(Message::SelectRow(id_a));
        assert_eq!(app.selected_id, Some(id_a));

        let _ = app.update(Message::Pause(id_a));
        assert_eq!(
            app.snapshot.items.iter().find(|i| i.id == id_a).unwrap().state,
            DownloadState::Paused
        );

        let _ = app.update(Message::PauseAll);
        assert!(app
            .snapshot
            .items
            .iter()
            .all(|i| i.state == DownloadState::Paused));

        let _ = app.update(Message::Resume(id_a));
        assert!(matches!(
            app.snapshot.items.iter().find(|i| i.id == id_a).unwrap().state,
            DownloadState::Queued | DownloadState::Probing | DownloadState::Downloading
        ));

        let _ = app.update(Message::Cancel(id_b));
        assert_eq!(
            app.snapshot.items.iter().find(|i| i.id == id_b).unwrap().state,
            DownloadState::Cancelled
        );

        let _ = app.update(Message::ClearDone);
        assert_eq!(app.snapshot.items.len(), 1);
        assert_eq!(app.snapshot.items[0].id, id_a);

        let _ = app.update(Message::Remove(id_a));
        assert!(app.snapshot.items.is_empty());
    }

    #[test]
    fn settings_tabs_toggles_and_save_persist() {
        let (_tmp, mut app) = make_test_app();
        let _ = app.update(Message::OpenSettings);
        assert!(matches!(app.modal, Modal::Settings(_)));

        let _ = app.update(Message::SettingsTabChanged(SettingsTab::General));
        let _ = app.update(Message::SettingsMaxConcurrentChanged(5));
        let _ = app.update(Message::SettingsDefaultSegmentsChanged(6));
        let _ = app.update(Message::SettingsLanguageChanged("tr".into()));
        let _ = app.update(Message::SettingsCloseToTrayToggled(false));
        let _ = app.update(Message::SettingsWatchClipboardToggled(false));
        let _ = app.update(Message::SettingsOrganizeToggled(false));
        let _ = app.update(Message::SettingsAutoStartToggled(false));
        let _ = app.update(Message::SettingsDetailOnStartToggled(false));
        let _ = app.update(Message::SettingsStartMinimizedToggled(false));

        let _ = app.update(Message::SettingsTabChanged(SettingsTab::Video));
        let _ = app.update(Message::SettingsVideoContainerChanged("mkv".into()));
        let _ = app.update(Message::SettingsVideoHeightChanged(720));
        let _ = app.update(Message::SettingsVideoFormatChanged("bv*+ba".into()));

        let _ = app.update(Message::SettingsTabChanged(SettingsTab::Capture));
        let _ = app.update(Message::SettingsToggleCaptureGroup("image".into(), true));
        let _ = app.update(Message::SettingsCustomExtChanged("whl, pak".into()));

        let _ = app.update(Message::SettingsTabChanged(SettingsTab::Browser));
        let _ = app.update(Message::SettingsSitesChanged("wetransfer.com, mega.nz".into()));
        let _ = app.update(Message::SettingsSave);

        assert!(matches!(app.modal, Modal::None));
        assert_eq!(app.settings.max_concurrent_downloads, 5);
        assert_eq!(app.settings.default_segments, 6);
        assert_eq!(app.settings.language, "tr");
        assert!(!app.settings.close_to_tray);
        assert!(!app.settings.watch_clipboard);
        assert_eq!(app.settings.video_container, "mkv");
        assert_eq!(app.settings.video_max_height, 720);
        assert!(app.settings.capture_group_ids.contains("image"));
        assert_eq!(app.settings.browser_only_sites, vec!["mega.nz", "wetransfer.com"]);
    }

    #[test]
    fn filters_search_theme_log_autoclose_wizard_and_clipboard_modal() {
        let (_tmp, mut app) = make_test_app();
        let _ = app.update(Message::SelectFilter(FilterKey::Active));
        assert_eq!(app.filter, FilterKey::Active);
        let _ = app.update(Message::SelectFilter(FilterKey::Category(FileCategory::Video)));
        assert_eq!(app.filter, FilterKey::Category(FileCategory::Video));
        let _ = app.update(Message::SearchChanged("hello".into()));
        assert_eq!(app.search, "hello");
        let _ = app.update(Message::ToggleDark);
        assert!(!app.dark);

        let id = Uuid::new_v4();
        let _ = app.update(Message::ToggleLog(id));
        assert_eq!(app.show_log_map.get(&id), Some(&true));
        let _ = app.update(Message::ToggleLog(id));
        assert_eq!(app.show_log_map.get(&id), Some(&false));

        let _ = app.update(Message::ToggleAutoClose(true));
        assert!(app.settings.auto_close_detail);

        // Extension wizard opens & Escape closes it.
        let _ = app.update(Message::OpenWizard);
        assert!(matches!(app.modal, Modal::ExtensionWizard));
        let _ = app.update(Message::KeyPressed(Key::Named(Named::Escape), Modifiers::empty()));
        assert!(matches!(app.modal, Modal::None));

        // Clipboard modal checkbox only applies on Ignore/Choose.
        app.modal = Modal::ClipboardPrompt {
            urls: vec!["https://example.com/file.zip".into()],
            prefer_video: false,
            stop_watching: false,
        };
        let _ = app.update(Message::ClipboardToggleStopWatching(true));
        assert!(app.settings.watch_clipboard); // not mutated until confirmed!
        let _ = app.update(Message::ClipboardIgnore);
        assert!(matches!(app.modal, Modal::None));
        assert!(!app.settings.watch_clipboard);
    }

    #[test]
    fn single_instance_wake_protocol_works() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let (tx, mut rx) = mpsc::unbounded_channel();
        std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                handle_wake_stream(stream, &tx);
            }
        });
        assert!(notify_existing_instance(&addr));
        assert!(rx.try_recv().is_ok());
    }

    #[tokio::test]
    async fn pre_download_confirmation_flow_works() {
        let (tmp, mut app) = make_test_app();
        app.store.set_runtime_handle(tokio::runtime::Handle::current());
        let mut s = app.store.settings();
        s.ask_before_download = true;
        s.auto_start = true;
        app.settings = app.store.update_settings(s);

        // Simulate browser extension sending a download via store.add()
        let added = app.store.add(NewDownloadRequest {
            url: "https://example.com/setup.exe".into(),
            file_name: Some("setup.exe".into()),
            directory: None,
            referer: None,
            user_agent: None,
            cookie_header: None,
            cookies: None,
            extra_headers: Default::default(),
            kind: DownloadKind::File,
            segments: None,
            source_browser: Some("chrome".into()),
        });
        // Must stay Queued (waiting for user confirmation!) with 0 bytes received.
        assert_eq!(added.state, DownloadState::Queued);
        assert_eq!(added.received_bytes, 0);
        app.snapshot = app.store.snapshot();

        // Open confirm draft, edit filename, dir, segments, and toggle don't ask again.
        let win_id = window::Id::unique();
        app.detail_windows.insert(win_id, added.id);
        app.ensure_confirm_draft(added.id);
        let _ = app.update(Message::ConfirmFileNameChanged(added.id, "renamed.exe".into()));
        let custom_dir = tmp.path().join("custom");
        let _ = app.update(Message::ConfirmDirChanged(
            added.id,
            custom_dir.to_string_lossy().to_string(),
        ));
        // ConfirmUseDefaultDir resets back to default download directory.
        let _ = app.update(Message::ConfirmUseDefaultDir(added.id));
        assert_eq!(
            app.confirm_drafts.get(&added.id).unwrap().directory,
            app.settings.download_directory.to_string_lossy().to_string()
        );
        // Set custom dir again to verify ConfirmStart applies edits.
        let _ = app.update(Message::ConfirmDirChanged(
            added.id,
            custom_dir.to_string_lossy().to_string(),
        ));
        let _ = app.update(Message::ConfirmSegmentsChanged(added.id, 6));
        let _ = app.update(Message::ConfirmDontAskToggled(added.id, true));

        // Confirm Start applies edits, persists ask_before_download=false, and starts item.
        let _ = app.update(Message::ConfirmStart(added.id, win_id));
        assert!(!app.settings.ask_before_download);
        let item = app
            .snapshot
            .items
            .iter()
            .find(|i| i.id == added.id)
            .unwrap();
        assert_eq!(item.file_name, "renamed.exe");
        assert_eq!(item.directory, custom_dir);
        assert_eq!(item.requested_segments, 6);
        assert!(matches!(
            item.state,
            DownloadState::Queued | DownloadState::Probing | DownloadState::Downloading
        ));

        // ConfirmLater keeps item queued and closes confirm window.
        let added2 = app.store.add_with_start(
            NewDownloadRequest {
                url: "https://example.com/later.zip".into(),
                file_name: None,
                directory: None,
                referer: None,
                user_agent: None,
                cookie_header: None,
                cookies: None,
                extra_headers: Default::default(),
                kind: DownloadKind::File,
                segments: None,
                source_browser: Some("chrome".into()),
            },
            false,
        );
        app.snapshot = app.store.snapshot();
        let win2 = window::Id::unique();
        app.detail_windows.insert(win2, added2.id);
        let _ = app.update(Message::ConfirmLater(added2.id, win2));
        assert!(!app.detail_windows.contains_key(&win2));
        assert!(app.snapshot.items.iter().any(|i| i.id == added2.id));

        // ConfirmCancel removes item and closes confirm window.
        let win3 = window::Id::unique();
        app.detail_windows.insert(win3, added2.id);
        let _ = app.update(Message::ConfirmCancel(added2.id, win3));
        assert!(!app.detail_windows.contains_key(&win3));
        assert!(!app.snapshot.items.iter().any(|i| i.id == added2.id));
    }

    #[test]
    fn site_exclusion_and_browser_handoff_work() {
        let (_tmp, mut app) = make_test_app();

        // 1. Add and remove excluded sites from Settings -> Browser tab.
        let _ = app.update(Message::OpenSettings);
        let _ = app.update(Message::SettingsNewSiteChanged("https://www.ProtectedSite.com/dl".into()));
        let _ = app.update(Message::SettingsAddSite);
        let _ = app.update(Message::SettingsSave);
        assert_eq!(app.settings.browser_only_sites, vec!["protectedsite.com"]);

        let _ = app.update(Message::OpenSettings);
        let _ = app.update(Message::SettingsRemoveSite("protectedsite.com".into()));
        let _ = app.update(Message::SettingsSave);
        assert!(app.settings.browser_only_sites.is_empty());

        // 2. Temporary browser hand-off bypasses host without permanently excluding it.
        let item1 = app.store.add_with_start(
            NewDownloadRequest {
                url: "https://tempblock.example/file.zip".into(),
                file_name: None,
                directory: None,
                referer: None,
                user_agent: None,
                cookie_header: None,
                cookies: None,
                extra_headers: Default::default(),
                kind: DownloadKind::File,
                segments: None,
                source_browser: Some("chrome".into()),
            },
            false,
        );
        app.snapshot = app.store.snapshot();
        let w1 = window::Id::unique();
        app.detail_windows.insert(w1, item1.id);
        let _ = app.update(Message::HandOffToBrowser(item1.id, w1));
        assert!(app.store.bypass_hosts().contains(&"tempblock.example".to_string()));
        assert!(!app.settings.browser_only_sites.contains(&"tempblock.example".to_string()));
        assert!(!app.snapshot.items.iter().any(|i| i.id == item1.id));

        // 3. Permanent "Don't Use on This Site" adds to browser_only_sites + bypasses + removes item.
        let item2 = app.store.add_with_start(
            NewDownloadRequest {
                url: "https://www.strictcdn.org/setup.exe".into(),
                file_name: None,
                directory: None,
                referer: None,
                user_agent: None,
                cookie_header: None,
                cookies: None,
                extra_headers: Default::default(),
                kind: DownloadKind::File,
                segments: None,
                source_browser: Some("chrome".into()),
            },
            false,
        );
        app.snapshot = app.store.snapshot();
        let w2 = window::Id::unique();
        app.detail_windows.insert(w2, item2.id);
        let _ = app.update(Message::ExcludeSiteAndHandOff(item2.id, w2));
        assert!(app.settings.browser_only_sites.contains(&"strictcdn.org".to_string()));
        assert!(app.store.bypass_hosts().contains(&"strictcdn.org".to_string()));
        assert!(!app.snapshot.items.iter().any(|i| i.id == item2.id));
    }
}

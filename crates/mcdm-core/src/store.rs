use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::cookies::write_netscape_cookies;
use crate::models::{
    file_name_from_url, sanitize_file_name, DownloadItem, DownloadItemView, DownloadKind,
    DownloadState, NewDownloadRequest, RuntimeItemState, ServerStatusInfo, StoreSnapshot,
};
use crate::segmented::{run_segmented_download, DownloadError, SegmentedConfig};
use crate::settings::AppSettings;
use crate::video::{
    is_signed_in_client_failure, is_youtube_url, locate_ytdlp, run_video_download,
    VideoDownloadConfig,
};

#[derive(Debug, Clone)]
pub enum StoreEvent {
    Snapshot(StoreSnapshot),
    DownloadAdded(DownloadItemView),
    DownloadCompleted(DownloadItemView),
    DownloadFailed(DownloadItemView),
}

struct InnerState {
    items: Vec<DownloadItem>,
    runtime: HashMap<Uuid, RuntimeItemState>,
    speed_samples: HashMap<Uuid, (u64, Instant)>,
    bypass_hosts: HashMap<String, DateTime<Utc>>,
    active_tokens: HashMap<Uuid, CancellationToken>,
    settings: AppSettings,
    server_running: bool,
    server_status_text: String,
    extension_connections: HashMap<String, DateTime<Utc>>,
    extension_versions: HashMap<String, String>,
    dirty: bool,
    rt_handle: Option<tokio::runtime::Handle>,
}

pub struct DownloadStore {
    inner: RwLock<InnerState>,
    data_dir: PathBuf,
    events: broadcast::Sender<StoreEvent>,
}

impl DownloadStore {
    pub fn new(data_dir: PathBuf) -> Arc<Self> {
        let _ = fs::create_dir_all(&data_dir);
        let settings = AppSettings::load(&data_dir);
        let items = load_items(&data_dir);
        let (events, _) = broadcast::channel(128);

        let store = Arc::new(Self {
            inner: RwLock::new(InnerState {
                items,
                runtime: HashMap::new(),
                speed_samples: HashMap::new(),
                bypass_hosts: HashMap::new(),
                active_tokens: HashMap::new(),
                settings,
                server_running: false,
                server_status_text: "Starting…".to_string(),
                extension_connections: HashMap::new(),
                extension_versions: HashMap::new(),
                dirty: false,
                rt_handle: None,
            }),
            data_dir,
            events,
        });

        store
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn subscribe(&self) -> broadcast::Receiver<StoreEvent> {
        self.events.subscribe()
    }

    pub fn set_runtime_handle(&self, handle: tokio::runtime::Handle) {
        self.inner.write().unwrap().rt_handle = Some(handle);
    }

    fn spawn_task<F>(&self, fut: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let handle = self
            .inner
            .read()
            .unwrap()
            .rt_handle
            .clone()
            .or_else(|| tokio::runtime::Handle::try_current().ok());
        if let Some(h) = handle {
            h.spawn(fut);
        } else {
            tokio::spawn(fut);
        }
    }

    /// Starts the 500ms ticker for speed calculation, debounced persistence, and snapshot emission.
    pub fn start_ticker(self: &Arc<Self>) {
        let store = self.clone();
        self.spawn_task(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(500));
            let mut tick_count: u64 = 0;
            loop {
                interval.tick().await;
                tick_count = tick_count.wrapping_add(1);
                store.tick(tick_count);
            }
        });
    }

    fn tick(&self, tick_count: u64) {
        let (emit, should_save) = {
            let mut st = self.inner.write().unwrap();
            let now_inst = Instant::now();
            let now_utc = Utc::now();
            let mut any_active = false;

            st.bypass_hosts.retain(|_, until| *until > now_utc);

            // Compute smoothed speed per active item.
            let active_ids: Vec<(Uuid, u64, DownloadState)> = st
                .items
                .iter()
                .filter(|i| i.state.is_active())
                .map(|i| (i.id, i.received_bytes, i.state))
                .collect();

            for (id, received, state) in active_ids {
                any_active = true;
                if state != DownloadState::Downloading {
                    if let Some(rt) = st.runtime.get_mut(&id) {
                        rt.speed = 0.0;
                    }
                    continue;
                }
                if let Some((prev_bytes, prev_time)) = st.speed_samples.get(&id).copied() {
                    let dt = now_inst.duration_since(prev_time).as_secs_f64();
                    if dt >= 0.25 {
                        let instant_speed = received.saturating_sub(prev_bytes) as f64 / dt;
                        let rt = st.runtime.entry(id).or_default();
                        // Blend slightly for readable speed display (yt-dlp also reports its own speed).
                        rt.speed = if rt.speed > 0.0 {
                            rt.speed * 0.45 + instant_speed * 0.55
                        } else {
                            instant_speed
                        };
                        st.speed_samples.insert(id, (received, now_inst));
                    }
                } else {
                    st.speed_samples.insert(id, (received, now_inst));
                }
            }

            let dirty = st.dirty;
            if dirty && tick_count.is_multiple_of(2) {
                st.dirty = false;
                (any_active, true)
            } else {
                (any_active, false)
            }
        };

        if should_save {
            self.save_now();
        }
        if emit {
            self.emit_snapshot();
        }
    }

    pub fn save_now(&self) {
        let items = {
            let st = self.inner.read().unwrap();
            st.items.clone()
        };
        let _ = save_items(&self.data_dir, &items);
    }

    pub fn settings(&self) -> AppSettings {
        self.inner.read().unwrap().settings.clone()
    }

    pub fn update_settings(&self, mut next: AppSettings) -> AppSettings {
        next.sanitize();
        let _ = next.save(&self.data_dir);
        {
            let mut st = self.inner.write().unwrap();
            st.settings = next.clone();
        }
        self.emit_snapshot();
        next
    }

    pub fn set_browser_only_site(&self, host: &str, on: bool) -> Vec<String> {
        let sites = {
            let mut st = self.inner.write().unwrap();
            st.settings.set_browser_only(host, on);
            let _ = st.settings.save(&self.data_dir);
            st.settings.browser_only_sites.clone()
        };
        self.emit_snapshot();
        sites
    }

    /// Temporarily bypass a host so the browser extension leaves downloads from it to the browser.
    pub fn bypass_host_temporarily(&self, url_or_host: &str, minutes: i64) {
        let Some(key) = crate::settings::site_key(url_or_host) else {
            return;
        };
        let until = Utc::now() + chrono::Duration::minutes(minutes.max(1));
        self.inner.write().unwrap().bypass_hosts.insert(key, until);
    }

    pub fn bypass_hosts(&self) -> Vec<String> {
        let now = Utc::now();
        let st = self.inner.read().unwrap();
        st.bypass_hosts
            .iter()
            .filter(|(_, until)| **until > now)
            .map(|(h, _)| h.clone())
            .collect()
    }

    pub fn set_server_status(&self, running: bool, status_text: String) {
        {
            let mut st = self.inner.write().unwrap();
            st.server_running = running;
            st.server_status_text = status_text;
        }
        self.emit_snapshot();
    }

    pub fn note_extension_connection(&self, browser: &str, version: Option<&str>) {
        let mut st = self.inner.write().unwrap();
        st.extension_connections.insert(browser.to_string(), Utc::now());
        if let Some(v) = version {
            st.extension_versions.insert(browser.to_string(), v.to_string());
        }
    }

    pub fn extension_maps(&self) -> (HashMap<String, DateTime<Utc>>, HashMap<String, String>) {
        let st = self.inner.read().unwrap();
        (
            st.extension_connections.clone(),
            st.extension_versions.clone(),
        )
    }

    pub fn snapshot(&self) -> StoreSnapshot {
        let st = self.inner.read().unwrap();
        let items: Vec<DownloadItemView> = st
            .items
            .iter()
            .map(|i| {
                let rt = st.runtime.get(&i.id).cloned().unwrap_or_default();
                DownloadItemView::from_item(i, &rt)
            })
            .collect();

        let active_count = items.iter().filter(|i| i.state.is_active()).count();
        let total_speed: f64 = items
            .iter()
            .filter(|i| i.state == DownloadState::Downloading)
            .map(|i| i.speed)
            .sum();

        let (sum_recv, sum_total) = items
            .iter()
            .filter(|i| i.state.is_active() && i.total_bytes > 0)
            .fold((0.0_f64, 0.0_f64), |(r, t), i| {
                (
                    r + (i.received_bytes.min(i.total_bytes as u64) as f64),
                    t + (i.total_bytes as f64),
                )
            });
        let overall_progress = if sum_total > 0.0 {
            Some((sum_recv / sum_total).clamp(0.0, 1.0))
        } else {
            None
        };

        StoreSnapshot {
            items,
            active_count,
            total_speed,
            overall_progress,
            server: ServerStatusInfo {
                running: st.server_running,
                port: st.settings.server_port,
                status_text: st.server_status_text.clone(),
                extension_connections: st.extension_connections.clone(),
                extension_versions: st.extension_versions.clone(),
            },
        }
    }

    pub fn emit_snapshot(&self) {
        let _ = self.events.send(StoreEvent::Snapshot(self.snapshot()));
    }

    pub fn active_count(&self) -> usize {
        self.inner
            .read()
            .unwrap()
            .items
            .iter()
            .filter(|i| i.state.is_active())
            .count()
    }

    pub fn add(self: &Arc<Self>, req: NewDownloadRequest) -> DownloadItemView {
        let settings = self.settings();
        let start_now = settings.auto_start && !settings.ask_before_download;
        self.add_with_start(req, start_now)
    }

    pub fn add_with_start(
        self: &Arc<Self>,
        req: NewDownloadRequest,
        start_now: bool,
    ) -> DownloadItemView {
        let id = Uuid::new_v4();
        let mut headers = req.extra_headers;
        if let Some(r) = req.referer.as_deref() {
            if !r.is_empty() {
                headers.insert("Referer".into(), r.to_string());
            }
        }
        if let Some(ua) = req.user_agent.as_deref() {
            if !ua.is_empty() {
                headers.insert("User-Agent".into(), ua.to_string());
            }
        }
        if let Some(ch) = req.cookie_header.as_deref() {
            if !ch.is_empty() {
                headers.insert("Cookie".into(), ch.to_string());
            }
        }

        let cookie_file = req.cookies.as_deref().and_then(|cookies| {
            if cookies.is_empty() {
                None
            } else {
                write_netscape_cookies(&self.data_dir.join("cookies"), id, cookies).ok()
            }
        });

        let settings = self.settings();
        let directory = req.directory.unwrap_or_else(|| settings.download_directory.clone());
        let file_name = req
            .file_name
            .as_deref()
            .map(sanitize_file_name)
            .filter(|n| !n.is_empty() && n != "download")
            .unwrap_or_else(|| file_name_from_url(&req.url, req.kind));

        let item = DownloadItem {
            id,
            url: req.url,
            file_name,
            directory,
            kind: req.kind,
            state: DownloadState::Queued,
            total_bytes: -1,
            received_bytes: 0,
            supports_ranges: false,
            segments: Vec::new(),
            headers,
            cookie_file,
            error_message: None,
            created_at: Utc::now(),
            completed_at: None,
            final_path: None,
            requested_segments: req.segments.unwrap_or(0).min(16),
            source_browser: req.source_browser,
        };

        let view = {
            let mut st = self.inner.write().unwrap();
            let rt = RuntimeItemState::default();
            let v = DownloadItemView::from_item(&item, &rt);
            st.items.insert(0, item);
            st.runtime.insert(id, rt);
            st.dirty = true;
            v
        };

        self.save_now();
        let _ = self.events.send(StoreEvent::DownloadAdded(view.clone()));
        self.emit_snapshot();

        if start_now {
            self.schedule_next();
        }
        view
    }

    /// Update options of a pending download (`Queued` with 0 bytes received) and start it immediately.
    pub fn start_pending(
        self: &Arc<Self>,
        id: Uuid,
        file_name: Option<String>,
        directory: Option<PathBuf>,
        segments: Option<u8>,
    ) {
        let changed = {
            let mut st = self.inner.write().unwrap();
            let mut found = false;
            if let Some(item) = st.items.iter_mut().find(|i| i.id == id) {
                if item.state == DownloadState::Queued && item.received_bytes == 0 {
                    if let Some(name) = file_name {
                        let clean = sanitize_file_name(&name);
                        if !clean.is_empty() && clean != "download" {
                            item.file_name = clean;
                        }
                    }
                    if let Some(dir) = directory {
                        if !dir.as_os_str().is_empty() {
                            item.directory = dir;
                        }
                    }
                    if let Some(seg) = segments {
                        item.requested_segments = seg.clamp(1, 16);
                    }
                    item.error_message = None;
                    found = true;
                }
            }
            if found {
                st.dirty = true;
            }
            found
        };
        if changed {
            self.save_now();
            self.emit_snapshot();
            self.schedule_next();
        }
    }

    pub fn pause(&self, id: Uuid) {
        let token = {
            let mut st = self.inner.write().unwrap();
            let token = st.active_tokens.remove(&id);
            if let Some(item) = st.items.iter_mut().find(|i| i.id == id) {
                if item.state.is_active() || item.state == DownloadState::Queued {
                    item.state = DownloadState::Paused;
                    item.error_message = None;
                    st.dirty = true;
                }
            }
            if let Some(rt) = st.runtime.get_mut(&id) {
                rt.speed = 0.0;
            }
            st.speed_samples.remove(&id);
            token
        };
        if let Some(t) = token {
            t.cancel();
        }
        self.save_now();
        self.emit_snapshot();
    }

    pub fn resume(self: &Arc<Self>, id: Uuid) {
        let changed = {
            let mut st = self.inner.write().unwrap();
            if let Some(item) = st.items.iter_mut().find(|i| i.id == id) {
                if matches!(
                    item.state,
                    DownloadState::Paused | DownloadState::Failed | DownloadState::Cancelled
                ) {
                    item.state = DownloadState::Queued;
                    item.error_message = None;
                    st.dirty = true;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if changed {
            self.save_now();
            self.emit_snapshot();
            self.schedule_next();
        }
    }

    pub fn cancel(&self, id: Uuid) {
        let (token, part_path) = {
            let mut st = self.inner.write().unwrap();
            let token = st.active_tokens.remove(&id);
            let mut part_path = None;
            if let Some(item) = st.items.iter_mut().find(|i| i.id == id) {
                if item.state != DownloadState::Completed {
                    item.state = DownloadState::Cancelled;
                    item.segments.clear();
                    part_path = Some(item.part_path());
                    st.dirty = true;
                }
            }
            if let Some(rt) = st.runtime.get_mut(&id) {
                rt.speed = 0.0;
            }
            st.speed_samples.remove(&id);
            (token, part_path)
        };
        if let Some(t) = token {
            t.cancel();
        }
        if let Some(p) = part_path {
            let _ = fs::remove_file(p);
        }
        self.save_now();
        self.emit_snapshot();
    }

    pub fn remove(&self, id: Uuid, delete_file: bool) {
        let (token, part_path, cookie_file, final_path) = {
            let mut st = self.inner.write().unwrap();
            let token = st.active_tokens.remove(&id);
            st.runtime.remove(&id);
            st.speed_samples.remove(&id);
            let removed = st.items.iter().position(|i| i.id == id).map(|idx| st.items.remove(idx));
            st.dirty = true;
            if let Some(item) = removed {
                (
                    token,
                    Some(item.part_path()),
                    item.cookie_file,
                    item.final_path,
                )
            } else {
                (token, None, None, None)
            }
        };
        if let Some(t) = token {
            t.cancel();
        }
        if let Some(p) = part_path {
            let _ = fs::remove_file(p);
        }
        if let Some(c) = cookie_file {
            let _ = fs::remove_file(c);
        }
        if delete_file {
            if let Some(fp) = final_path {
                let _ = fs::remove_file(fp);
            }
        }
        self.save_now();
        self.emit_snapshot();
    }

    pub fn clear_completed(&self) {
        let mut st = self.inner.write().unwrap();
        let before = st.items.len();
        let removed_ids: Vec<Uuid> = st
            .items
            .iter()
            .filter(|i| matches!(i.state, DownloadState::Completed | DownloadState::Cancelled))
            .map(|i| i.id)
            .collect();
        for id in &removed_ids {
            st.runtime.remove(id);
            st.speed_samples.remove(id);
        }
        st.items
            .retain(|i| !matches!(i.state, DownloadState::Completed | DownloadState::Cancelled));
        if st.items.len() != before {
            st.dirty = true;
        }
        drop(st);
        self.save_now();
        self.emit_snapshot();
    }

    pub fn pause_all(&self) {
        let ids: Vec<Uuid> = {
            let st = self.inner.read().unwrap();
            st.items
                .iter()
                .filter(|i| i.state.is_active() || i.state == DownloadState::Queued)
                .map(|i| i.id)
                .collect()
        };
        for id in ids {
            self.pause(id);
        }
    }

    pub fn resume_all(self: &Arc<Self>) {
        let ids: Vec<Uuid> = {
            let st = self.inner.read().unwrap();
            st.items
                .iter()
                .filter(|i| i.state == DownloadState::Paused)
                .map(|i| i.id)
                .collect()
        };
        for id in ids {
            self.resume(id);
        }
    }

    pub fn schedule_next(self: &Arc<Self>) {
        let to_start: Vec<DownloadItem> = {
            let mut st = self.inner.write().unwrap();
            let active = st.items.iter().filter(|i| i.state.is_active()).count();
            let slots = st.settings.max_concurrent_downloads.saturating_sub(active);
            if slots == 0 {
                return;
            }
            let mut started = Vec::new();
            let mut dirty = false;
            for item in st.items.iter_mut().rev() {
                if started.len() >= slots {
                    break;
                }
                if item.state == DownloadState::Queued {
                    item.state = DownloadState::Probing;
                    item.error_message = None;
                    dirty = true;
                    started.push(item.clone());
                }
            }
            if dirty {
                st.dirty = true;
            }
            started
        };

        for item in to_start {
            match item.kind {
                DownloadKind::File => self.spawn_file_download(item),
                DownloadKind::Video => self.spawn_video_download(item, true),
            }
        }
        self.emit_snapshot();
    }

    fn destination_dir(item: &DownloadItem, settings: &AppSettings) -> PathBuf {
        if settings.organize_by_category {
            item.directory.join(item.category().folder_name())
        } else {
            item.directory.clone()
        }
    }

    fn spawn_file_download(self: &Arc<Self>, item: DownloadItem) {
        let token = CancellationToken::new();
        {
            let mut st = self.inner.write().unwrap();
            st.active_tokens.insert(item.id, token.clone());
            st.runtime.entry(item.id).or_default().stage = "Connecting…".to_string();
        }

        let settings = self.settings();
        let seg_count = if item.requested_segments > 0 {
            item.requested_segments
        } else {
            settings.default_segments
        };

        let store_probe = self.clone();
        let store_prog = self.clone();
        let store_done = self.clone();
        let id = item.id;
        let part_path = item.part_path();
        let config = SegmentedConfig {
            url: item.url.clone(),
            headers: item.headers.clone(),
            part_path: part_path.clone(),
            segment_count: seg_count,
            resume_segments: item.segments.clone(),
            resume_total: item.total_bytes,
        };

        self.spawn_task(async move {
            let res = run_segmented_download(
                config,
                token,
                move |probe| {
                    let mut st = store_probe.inner.write().unwrap();
                    if let Some(it) = st.items.iter_mut().find(|i| i.id == id) {
                        if probe.total_bytes >= 0 {
                            it.total_bytes = probe.total_bytes;
                        }
                        it.supports_ranges = probe.supports_ranges;
                        if let Some(suggested) = probe.suggested_file_name {
                            it.file_name = suggested;
                        }
                        if it.state == DownloadState::Probing {
                            it.state = DownloadState::Downloading;
                        }
                        st.dirty = true;
                    }
                    if let Some(rt) = st.runtime.get_mut(&id) {
                        rt.stage = if probe.supports_ranges {
                            "Downloading (multi-connection)".to_string()
                        } else {
                            "Downloading".to_string()
                        };
                    }
                },
                move |prog| {
                    let mut st = store_prog.inner.write().unwrap();
                    if let Some(it) = st.items.iter_mut().find(|i| i.id == id) {
                        it.received_bytes = prog.received;
                        if let Some(t) = prog.total_bytes {
                            it.total_bytes = t;
                        }
                        if !prog.segments.is_empty() {
                            it.segments = prog.segments;
                        }
                        if it.state == DownloadState::Probing {
                            it.state = DownloadState::Downloading;
                        }
                        st.dirty = true;
                    }
                },
            )
            .await;

            match res {
                Ok(()) => {
                    let finalized = {
                        let settings = store_done.settings();
                        let current_item = {
                            let st = store_done.inner.read().unwrap();
                            st.items.iter().find(|i| i.id == id).cloned()
                        };
                        match current_item {
                            Some(it) => {
                                let dest_dir = Self::destination_dir(&it, &settings);
                                move_part_to_destination(&part_path, &dest_dir, &it.file_name)
                            }
                            None => Err("Item removed".to_string()),
                        }
                    };

                    let completed_view = {
                        let mut st = store_done.inner.write().unwrap();
                        st.active_tokens.remove(&id);
                        st.speed_samples.remove(&id);
                        if let Some(rt) = st.runtime.get_mut(&id) {
                            rt.speed = 0.0;
                            rt.stage = "Completed".to_string();
                        }
                        match finalized {
                            Ok(final_path) => {
                                let rt = st.runtime.get(&id).cloned().unwrap_or_default();
                                let mut view = None;
                                if let Some(it) = st.items.iter_mut().find(|i| i.id == id) {
                                    it.state = DownloadState::Completed;
                                    it.completed_at = Some(Utc::now());
                                    if let Some(name) = final_path.file_name().and_then(|n| n.to_str()) {
                                        it.file_name = name.to_string();
                                    }
                                    it.final_path = Some(final_path);
                                    if it.total_bytes > 0 {
                                        it.received_bytes = it.total_bytes as u64;
                                    }
                                    view = Some(DownloadItemView::from_item(it, &rt));
                                }
                                if view.is_some() {
                                    st.dirty = true;
                                }
                                view
                            }
                            Err(msg) => {
                                if let Some(it) = st.items.iter_mut().find(|i| i.id == id) {
                                    it.state = DownloadState::Failed;
                                    it.error_message = Some(msg);
                                    st.dirty = true;
                                }
                                None
                            }
                        }
                    };

                    store_done.save_now();
                    if let Some(v) = completed_view {
                        let _ = store_done.events.send(StoreEvent::DownloadCompleted(v));
                    }
                    store_done.emit_snapshot();
                    store_done.schedule_next();
                }
                Err(DownloadError::Cancelled) => {
                    let mut st = store_done.inner.write().unwrap();
                    st.active_tokens.remove(&id);
                    st.speed_samples.remove(&id);
                    st.dirty = true;
                    drop(st);
                    store_done.save_now();
                    store_done.emit_snapshot();
                    store_done.schedule_next();
                }
                Err(e) => {
                    let failed_view = {
                        let mut st = store_done.inner.write().unwrap();
                        st.active_tokens.remove(&id);
                        st.speed_samples.remove(&id);
                        if let Some(rt) = st.runtime.get_mut(&id) {
                            rt.speed = 0.0;
                            rt.stage = "Error".to_string();
                        }
                        let rt = st.runtime.get(&id).cloned().unwrap_or_default();
                        let view = if let Some(it) = st.items.iter_mut().find(|i| i.id == id) {
                            if it.state.is_active() {
                                it.state = DownloadState::Failed;
                                it.error_message = Some(e.to_string());
                                Some(DownloadItemView::from_item(it, &rt))
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if view.is_some() {
                            st.dirty = true;
                        }
                        view
                    };
                    store_done.save_now();
                    if let Some(v) = failed_view {
                        let _ = store_done.events.send(StoreEvent::DownloadFailed(v));
                    }
                    store_done.emit_snapshot();
                    store_done.schedule_next();
                }
            }
        });
    }

    fn spawn_video_download(self: &Arc<Self>, item: DownloadItem, use_cookies: bool) {
        let settings = self.settings();
        let Some(ytdlp) = locate_ytdlp(&settings.ytdlp_path, &self.data_dir) else {
            let mut st = self.inner.write().unwrap();
            if let Some(it) = st.items.iter_mut().find(|i| i.id == item.id) {
                it.state = DownloadState::Failed;
                it.error_message = Some(
                    "yt-dlp not found. Install it or click 'Update yt-dlp' in Settings.".to_string(),
                );
                st.dirty = true;
            }
            drop(st);
            self.save_now();
            self.emit_snapshot();
            self.schedule_next();
            return;
        };

        let token = CancellationToken::new();
        let output_dir = Self::destination_dir(&item, &settings);
        {
            let mut st = self.inner.write().unwrap();
            st.active_tokens.insert(item.id, token.clone());
            let rt = st.runtime.entry(item.id).or_default();
            rt.stage = "Starting yt-dlp…".to_string();
            rt.video_base_bytes = 0;
            rt.video_last_downloaded = 0;
            rt.video_approx_total = 0;
        }

        let id = item.id;
        let url = item.url.clone();
        let config = VideoDownloadConfig {
            executable: ytdlp,
            url: item.url.clone(),
            output_dir,
            format_args: settings.ytdlp_format_arguments(),
            headers: item.headers.clone(),
            cookie_file: item.cookie_file.clone(),
            use_cookies,
            data_dir: self.data_dir.clone(),
        };

        let store_prog = self.clone();
        let store_line = self.clone();
        let store_stage = self.clone();
        let store_done = self.clone();

        self.spawn_task(async move {
            let res = run_video_download(
                config,
                token,
                move |p| {
                    let mut st = store_prog.inner.write().unwrap();
                    let (recv, tot) = {
                        let rt = st.runtime.entry(id).or_default();
                        if p.downloaded < rt.video_last_downloaded / 2 && rt.video_last_downloaded > 0 {
                            // yt-dlp switched to the next stream (e.g. audio after video).
                            rt.video_base_bytes = rt.video_base_bytes.saturating_add(rt.video_last_downloaded);
                        }
                        rt.video_last_downloaded = p.downloaded;
                        if p.total > 0 {
                            let combined = (rt.video_base_bytes as i64).saturating_add(p.total);
                            rt.video_approx_total = rt.video_approx_total.max(combined);
                        }
                        if p.speed > 0.0 {
                            rt.speed = p.speed;
                        }
                        (
                            rt.video_base_bytes.saturating_add(p.downloaded),
                            rt.video_approx_total,
                        )
                    };
                    if let Some(it) = st.items.iter_mut().find(|i| i.id == id) {
                        it.state = DownloadState::Downloading;
                        it.received_bytes = recv;
                        if tot > 0 {
                            it.total_bytes = tot;
                        }
                        st.dirty = true;
                    }
                },
                move |line| {
                    let mut st = store_line.inner.write().unwrap();
                    let rt = st.runtime.entry(id).or_default();
                    if rt.log.len() > 24_000 {
                        let cut = rt.log.len() - 16_000;
                        if let Some(nl) = rt.log[cut..].find('\n') {
                            rt.log.drain(..cut + nl + 1);
                        } else {
                            rt.log.clear();
                        }
                    }
                    rt.log.push_str(line);
                    rt.log.push('\n');
                },
                move |stage| {
                    let mut st = store_stage.inner.write().unwrap();
                    st.runtime.entry(id).or_default().stage = stage.to_string();
                },
            )
            .await;

            match res {
                Ok(final_path) => {
                    let completed_view = {
                        let mut st = store_done.inner.write().unwrap();
                        st.active_tokens.remove(&id);
                        st.speed_samples.remove(&id);
                        if let Some(rt) = st.runtime.get_mut(&id) {
                            rt.speed = 0.0;
                            rt.stage = "Completed".to_string();
                        }
                        let rt = st.runtime.get(&id).cloned().unwrap_or_default();
                        let view = if let Some(it) = st.items.iter_mut().find(|i| i.id == id) {
                            it.state = DownloadState::Completed;
                            it.completed_at = Some(Utc::now());
                            if let Some(fp) = final_path {
                                if let Some(name) = fp.file_name().and_then(|n| n.to_str()) {
                                    it.file_name = name.to_string();
                                }
                                if let Ok(meta) = fs::metadata(&fp) {
                                    it.total_bytes = meta.len() as i64;
                                    it.received_bytes = meta.len();
                                }
                                it.final_path = Some(fp);
                            }
                            Some(DownloadItemView::from_item(it, &rt))
                        } else {
                            None
                        };
                        if view.is_some() {
                            st.dirty = true;
                        }
                        view
                    };
                    store_done.save_now();
                    if let Some(v) = completed_view {
                        let _ = store_done.events.send(StoreEvent::DownloadCompleted(v));
                    }
                    store_done.emit_snapshot();
                    store_done.schedule_next();
                }
                Err(msg) if msg == "cancelled" => {
                    let mut st = store_done.inner.write().unwrap();
                    st.active_tokens.remove(&id);
                    st.speed_samples.remove(&id);
                    st.dirty = true;
                    drop(st);
                    store_done.save_now();
                    store_done.emit_snapshot();
                    store_done.schedule_next();
                }
                Err(msg) => {
                    // Retry YouTube downloads once without cookies if signed-in client was rejected.
                    let should_retry_cookieless = if use_cookies
                        && is_youtube_url(&url)
                        && is_signed_in_client_failure(&msg)
                    {
                        let mut st = store_done.inner.write().unwrap();
                        let rt = st.runtime.entry(id).or_default();
                        if !rt.retried_without_cookies {
                            rt.retried_without_cookies = true;
                            rt.log.push_str("\nRetrying without cookies...\n");
                            rt.stage = "Retrying without cookies…".to_string();
                            st.active_tokens.remove(&id);
                            st.items.iter().find(|i| i.id == id).cloned()
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    if let Some(retry_item) = should_retry_cookieless {
                        store_done.spawn_video_download(retry_item, false);
                        return;
                    }

                    let failed_view = {
                        let mut st = store_done.inner.write().unwrap();
                        st.active_tokens.remove(&id);
                        st.speed_samples.remove(&id);
                        if let Some(rt) = st.runtime.get_mut(&id) {
                            rt.speed = 0.0;
                            rt.stage = "Error".to_string();
                        }
                        let rt = st.runtime.get(&id).cloned().unwrap_or_default();
                        let view = if let Some(it) = st.items.iter_mut().find(|i| i.id == id) {
                            if it.state.is_active() {
                                it.state = DownloadState::Failed;
                                it.error_message = Some(msg);
                                Some(DownloadItemView::from_item(it, &rt))
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if view.is_some() {
                            st.dirty = true;
                        }
                        view
                    };
                    store_done.save_now();
                    if let Some(v) = failed_view {
                        let _ = store_done.events.send(StoreEvent::DownloadFailed(v));
                    }
                    store_done.emit_snapshot();
                    store_done.schedule_next();
                }
            }
        });
    }
}

fn unique_destination_path(dir: &Path, file_name: &str) -> PathBuf {
    let candidate = dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, Some(e)),
        _ => (file_name, None),
    };
    for i in 1..10_000 {
        let next_name = match ext {
            Some(e) => format!("{stem} ({i}).{e}"),
            None => format!("{stem} ({i})"),
        };
        let next = dir.join(next_name);
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{}-{file_name}", Uuid::new_v4()))
}

fn move_part_to_destination(part: &Path, dest_dir: &Path, file_name: &str) -> Result<PathBuf, String> {
    fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Could not create destination folder: {e}"))?;
    let dest = unique_destination_path(dest_dir, file_name);
    if fs::rename(part, &dest).is_ok() {
        return Ok(dest);
    }
    // Fallback for cross-volume moves.
    fs::copy(part, &dest).map_err(|e| format!("Could not copy completed file: {e}"))?;
    let _ = fs::remove_file(part);
    Ok(dest)
}

fn load_items(data_dir: &Path) -> Vec<DownloadItem> {
    let path = data_dir.join("downloads.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut items: Vec<DownloadItem> = serde_json::from_str(&raw).unwrap_or_default();
    for item in &mut items {
        if item.state.is_active() {
            item.state = DownloadState::Paused;
        }
    }
    items
}

fn save_items(data_dir: &Path, items: &[DownloadItem]) -> std::io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let path = data_dir.join("downloads.json");
    let tmp = data_dir.join("downloads.json.tmp");
    let bytes = serde_json::to_vec_pretty(items)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    fs::write(&tmp, bytes)?;
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, &path)?;
    Ok(())
}

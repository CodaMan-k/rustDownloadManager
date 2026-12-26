use std::collections::HashMap;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DownloadKind {
    #[default]
    File,
    Video,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DownloadState {
    #[default]
    Queued,
    Probing,
    Downloading,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadState {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Probing | Self::Downloading)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Probing => "probing",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentInfo {
    pub start: u64,
    /// Inclusive byte offset.
    pub end: u64,
    #[serde(default)]
    pub received: u64,
}

impl SegmentInfo {
    pub fn length(&self) -> u64 {
        self.end.saturating_sub(self.start).saturating_add(1)
    }

    pub fn is_done(&self) -> bool {
        self.received >= self.length()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileCategory {
    Image,
    Music,
    Video,
    Apps,
    Document,
    Compressed,
    Other,
}

impl FileCategory {
    pub const ALL: [Self; 7] = [
        Self::Image,
        Self::Music,
        Self::Video,
        Self::Apps,
        Self::Document,
        Self::Compressed,
        Self::Other,
    ];

    pub fn folder_name(self) -> &'static str {
        match self {
            Self::Image => "Images",
            Self::Music => "Music",
            Self::Video => "Video",
            Self::Apps => "Apps",
            Self::Document => "Documents",
            Self::Compressed => "Archives",
            Self::Other => "Other",
        }
    }

    pub fn detect(file_name: &str, kind: DownloadKind) -> Self {
        if kind == DownloadKind::Video {
            return Self::Video;
        }
        let ext = file_name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext.is_empty() {
            return Self::Other;
        }
        for g in crate::capture::GROUPS {
            if g.extensions.iter().any(|candidate| *candidate == ext) {
                return g.category;
            }
        }
        Self::Other
    }
}

/// Persistent download record stored in `downloads.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadItem {
    pub id: Uuid,
    pub url: String,
    pub file_name: String,
    pub directory: PathBuf,
    #[serde(default)]
    pub kind: DownloadKind,
    #[serde(default)]
    pub state: DownloadState,
    #[serde(default = "default_total_bytes")]
    pub total_bytes: i64,
    #[serde(default)]
    pub received_bytes: u64,
    #[serde(default)]
    pub supports_ranges: bool,
    #[serde(default)]
    pub segments: Vec<SegmentInfo>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub cookie_file: Option<PathBuf>,
    #[serde(default)]
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub completed_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub final_path: Option<PathBuf>,
    /// 0 means "use settings default".
    #[serde(default)]
    pub requested_segments: u8,
    #[serde(default)]
    pub source_browser: Option<String>,
}

fn default_total_bytes() -> i64 {
    -1
}

impl DownloadItem {
    pub fn category(&self) -> FileCategory {
        FileCategory::detect(&self.file_name, self.kind)
    }

    pub fn part_path(&self) -> PathBuf {
        self.directory
            .join(format!(".dm-{}.part", self.id))
    }

    pub fn progress(&self) -> f64 {
        if self.state == DownloadState::Completed {
            return 1.0;
        }
        if self.total_bytes <= 0 {
            return 0.0;
        }
        ((self.received_bytes as f64) / (self.total_bytes as f64)).clamp(0.0, 1.0)
    }
}

/// UI-facing view of a download item including transient runtime fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadItemView {
    pub id: Uuid,
    pub url: String,
    pub file_name: String,
    pub directory: PathBuf,
    pub kind: DownloadKind,
    pub category: FileCategory,
    pub state: DownloadState,
    pub total_bytes: i64,
    pub received_bytes: u64,
    pub supports_ranges: bool,
    pub segments: Vec<SegmentInfo>,
    pub error_message: Option<String>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    pub final_path: Option<PathBuf>,
    pub requested_segments: u8,
    pub source_browser: Option<String>,
    pub speed: f64,
    pub eta_seconds: Option<f64>,
    pub progress: f64,
    pub stage: String,
    pub log: String,
    pub last_http_status: Option<u16>,
}

#[derive(Debug, Clone, Default)]
pub struct RuntimeItemState {
    pub speed: f64,
    pub stage: String,
    pub log: String,
    pub last_http_status: Option<u16>,
    pub video_base_bytes: u64,
    pub video_last_downloaded: u64,
    pub video_approx_total: i64,
    pub retried_without_cookies: bool,
}

impl DownloadItemView {
    pub fn from_item(item: &DownloadItem, rt: &RuntimeItemState) -> Self {
        let eta_seconds = if item.total_bytes > 0 && rt.speed > 1.0 && item.state == DownloadState::Downloading {
            let remaining = (item.total_bytes as u64).saturating_sub(item.received_bytes);
            Some(remaining as f64 / rt.speed)
        } else {
            None
        };
        Self {
            id: item.id,
            url: item.url.clone(),
            file_name: item.file_name.clone(),
            directory: item.directory.clone(),
            kind: item.kind,
            category: item.category(),
            state: item.state,
            total_bytes: item.total_bytes,
            received_bytes: item.received_bytes,
            supports_ranges: item.supports_ranges,
            segments: item.segments.clone(),
            error_message: item.error_message.clone(),
            created_at: item.created_at,
            completed_at: item.completed_at,
            final_path: item.final_path.clone(),
            requested_segments: item.requested_segments,
            source_browser: item.source_browser.clone(),
            speed: rt.speed,
            eta_seconds,
            progress: item.progress(),
            stage: rt.stage.clone(),
            log: rt.log.clone(),
            last_http_status: rt.last_http_status,
        }
    }
}

/// Cookie shape sent by Chromium/Firefox `cookies.getAll` in the browser extension.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserCookie {
    #[serde(default)]
    pub domain: String,
    #[serde(default = "default_cookie_path")]
    pub path: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub expiration_date: Option<f64>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub http_only: bool,
}

fn default_cookie_path() -> String {
    "/".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewDownloadRequest {
    pub url: String,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub directory: Option<PathBuf>,
    #[serde(default)]
    pub referer: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub cookie_header: Option<String>,
    #[serde(default)]
    pub cookies: Option<Vec<BrowserCookie>>,
    #[serde(default)]
    pub extra_headers: HashMap<String, String>,
    #[serde(default)]
    pub kind: DownloadKind,
    #[serde(default)]
    pub segments: Option<u8>,
    #[serde(default)]
    pub source_browser: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatusInfo {
    pub running: bool,
    pub port: u16,
    pub status_text: String,
    pub extension_connections: HashMap<String, DateTime<Utc>>,
    pub extension_versions: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreSnapshot {
    pub items: Vec<DownloadItemView>,
    pub active_count: usize,
    pub total_speed: f64,
    pub overall_progress: Option<f64>,
    pub server: ServerStatusInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserExtensionStatus {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub connected: bool,
    pub last_seen: Option<DateTime<Utc>>,
    pub extension_version: Option<String>,
    pub files_prepared: bool,
    pub plugin_folder: PathBuf,
    pub extensions_url: String,
    pub is_firefox: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsStatus {
    pub ytdlp_path: Option<PathBuf>,
    pub ytdlp_version: Option<String>,
    pub ffmpeg_path: Option<PathBuf>,
    pub deno_path: Option<PathBuf>,
}

/// Sanitize a filename so it is safe on Windows filesystems.
pub fn sanitize_file_name(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_matches('"')
        .replace(['<', '>', ':', '"', '/', '\\', '|', '?', '*'], "_");
    let cleaned: String = trimmed
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let cleaned = cleaned.trim_matches([' ', '.']).to_string();
    let cleaned = if cleaned.is_empty() {
        "download".to_string()
    } else {
        cleaned
    };

    // Guard reserved Windows device names.
    let upper_stem = cleaned
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    let reserved = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if reserved.contains(&upper_stem.as_str()) {
        format!("_{cleaned}")
    } else if cleaned.len() > 200 {
        cleaned.chars().take(200).collect()
    } else {
        cleaned
    }
}

/// Guess a reasonable filename from a URL string.
pub fn file_name_from_url(url_str: &str, kind: DownloadKind) -> String {
    if let Ok(parsed) = url::Url::parse(url_str) {
        if let Some(last) = parsed.path_segments().and_then(|mut s| s.rfind(|seg| !seg.is_empty())) {
            let decoded = percent_encoding::percent_decode_str(last)
                .decode_utf8_lossy()
                .to_string();
            let sanitized = sanitize_file_name(&decoded);
            if sanitized != "download" {
                return sanitized;
            }
        }
        if kind == DownloadKind::Video {
            if let Some(host) = parsed.host_str() {
                return sanitize_file_name(&format!("video-{host}.mp4"));
            }
        }
    }
    if kind == DownloadKind::Video {
        "video.mp4".to_string()
    } else {
        "download".to_string()
    }
}

pub fn is_valid_http_url(url_str: &str) -> bool {
    match url::Url::parse(url_str) {
        Ok(u) => matches!(u.scheme(), "http" | "https") && u.host_str().is_some(),
        Err(_) => false,
    }
}

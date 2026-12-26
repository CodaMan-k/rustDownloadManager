use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::capture;
use crate::DEFAULT_SERVER_PORT;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub download_directory: PathBuf,
    pub max_concurrent_downloads: usize,
    pub default_segments: u8,
    pub server_port: u16,
    pub ytdlp_path: String,
    pub video_container: String,
    /// 0 = best, >0 = max height (e.g. 1080), -1 = m4a audio, -2 = mp3 audio.
    pub video_max_height: i32,
    pub video_format: String,
    pub auto_start: bool,
    #[serde(default = "default_true")]
    pub ask_before_download: bool,
    pub notify_on_complete: bool,
    pub show_detail_on_start: bool,
    pub auto_close_detail: bool,
    pub watch_clipboard: bool,
    pub capture_group_ids: HashSet<String>,
    pub custom_extensions: String,
    pub organize_by_category: bool,
    pub start_minimized_to_tray: bool,
    pub close_to_tray: bool,
    pub launch_at_login: bool,
    pub browser_only_sites: Vec<String>,
    /// "system" | "en" | "tr"
    pub language: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            download_directory: default_download_dir(),
            max_concurrent_downloads: 3,
            default_segments: 8,
            server_port: DEFAULT_SERVER_PORT,
            ytdlp_path: String::new(),
            video_container: "mp4".to_string(),
            video_max_height: 1080,
            video_format: String::new(),
            auto_start: true,
            ask_before_download: true,
            notify_on_complete: true,
            show_detail_on_start: true,
            auto_close_detail: false,
            watch_clipboard: true,
            capture_group_ids: capture::default_group_ids(),
            custom_extensions: String::new(),
            organize_by_category: true,
            start_minimized_to_tray: true,
            close_to_tray: true,
            launch_at_login: false,
            browser_only_sites: Vec::new(),
            language: "system".to_string(),
        }
    }
}

fn default_true() -> bool {
    true
}

pub fn default_download_dir() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|u| u.download_dir().map(Path::to_path_buf))
        .or_else(|| directories::UserDirs::new().map(|u| u.home_dir().join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("Downloads"))
}

pub fn app_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local).join("MCDownloadManager");
        }
    }
    directories::BaseDirs::new()
        .map(|b| b.data_local_dir().join("MCDownloadManager"))
        .unwrap_or_else(|| PathBuf::from(".mcdm-data"))
}

impl AppSettings {
    pub fn sanitize(&mut self) {
        self.max_concurrent_downloads = self.max_concurrent_downloads.clamp(1, 16);
        self.default_segments = self.default_segments.clamp(1, 16);
        self.server_port = self.server_port.clamp(1024, 65535);
        if !["mp4", "webm", "mkv", "original"].contains(&self.video_container.as_str()) {
            self.video_container = "mp4".to_string();
        }
        if !["system", "en", "tr"].contains(&self.language.as_str()) {
            self.language = "system".to_string();
        }
    }

    pub fn capture_extensions(&self) -> Vec<String> {
        capture::extensions(&self.capture_group_ids, &self.custom_extensions)
    }

    pub fn set_browser_only(&mut self, host: &str, enabled: bool) {
        let Some(key) = site_key(host) else {
            return;
        };
        if enabled {
            if !self.browser_only_sites.iter().any(|h| h == &key) {
                self.browser_only_sites.push(key);
                self.browser_only_sites.sort();
            }
        } else {
            self.browser_only_sites.retain(|h| h != &key);
        }
    }

    /// Build yt-dlp format selection arguments matching the reference Swift app.
    pub fn ytdlp_format_arguments(&self) -> Vec<String> {
        let custom = self.video_format.trim();
        if !custom.is_empty() {
            let merge = if self.video_container == "original" {
                "mkv"
            } else {
                &self.video_container
            };
            return vec![
                "-f".into(),
                custom.into(),
                "--merge-output-format".into(),
                merge.into(),
            ];
        }
        if self.video_max_height == -1 {
            return vec![
                "-f".into(),
                "ba/b".into(),
                "-x".into(),
                "--audio-format".into(),
                "m4a".into(),
                "--audio-quality".into(),
                "0".into(),
            ];
        }
        if self.video_max_height == -2 {
            return vec![
                "-f".into(),
                "ba/b".into(),
                "-x".into(),
                "--audio-format".into(),
                "mp3".into(),
                "--audio-quality".into(),
                "0".into(),
            ];
        }
        let h = if self.video_max_height > 0 {
            format!("[height<={}]", self.video_max_height)
        } else {
            String::new()
        };
        match self.video_container.as_str() {
            "mp4" => vec![
                "-f".into(),
                format!(
                    "bv*{h}[vcodec^=avc1]+ba[acodec^=mp4a]/bv*{h}[ext=mp4]+ba[ext=m4a]/bv*{h}+ba/b{h}/b"
                ),
                "--merge-output-format".into(),
                "mp4".into(),
                "--remux-video".into(),
                "mp4".into(),
            ],
            "webm" => vec![
                "-f".into(),
                format!("bv*{h}[ext=webm]+ba[ext=webm]/bv*{h}+ba/b{h}/b"),
                "--merge-output-format".into(),
                "webm".into(),
            ],
            "mkv" => vec![
                "-f".into(),
                format!("bv*{h}+ba/b{h}/b"),
                "--merge-output-format".into(),
                "mkv".into(),
            ],
            _ => vec!["-f".into(), format!("bv*{h}+ba/b{h}/b")],
        }
    }

    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("settings.json");
        let mut settings: Self = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        settings.sanitize();
        settings
    }

    pub fn save(&self, data_dir: &Path) -> io::Result<()> {
        fs::create_dir_all(data_dir)?;
        let path = data_dir.join("settings.json");
        let tmp = data_dir.join("settings.json.tmp");
        let json = serde_json::to_vec_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        fs::write(&tmp, json)?;
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
        fs::rename(&tmp, &path)?;
        Ok(())
    }
}

/// Normalize a hostname (strip scheme, path, port, leading `www.`, lowercase).
pub fn site_key(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    let host = if trimmed.contains("://") {
        url::Url::parse(&trimmed)
            .ok()
            .and_then(|u| u.host_str().map(String::from))?
    } else {
        trimmed
            .split('/')
            .next()
            .unwrap_or("")
            .split(':')
            .next()
            .unwrap_or("")
            .to_string()
    };
    let host = host.strip_prefix("www.").unwrap_or(&host).trim_matches('.');
    if host.is_empty() || !host.contains('.') {
        return None;
    }
    Some(host.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_key_normalizes_hosts() {
        assert_eq!(site_key("https://www.WeTransfer.com:443/downloads"), Some("wetransfer.com".into()));
        assert_eq!(site_key("WWW.Example.org"), Some("example.org".into()));
        assert_eq!(site_key("localhost"), None);
        assert_eq!(site_key(""), None);
    }

    #[test]
    fn ytdlp_format_args_cover_all_modes() {
        let mut s = AppSettings::default();
        let mp4 = s.ytdlp_format_arguments();
        assert!(mp4.contains(&"--merge-output-format".to_string()));
        assert!(mp4.contains(&"mp4".to_string()));

        s.video_max_height = -2;
        let mp3 = s.ytdlp_format_arguments();
        assert!(mp3.contains(&"mp3".to_string()));

        s.video_max_height = -1;
        let m4a = s.ytdlp_format_arguments();
        assert!(m4a.contains(&"m4a".to_string()));

        s.video_format = "best[height<=720]".into();
        let custom = s.ytdlp_format_arguments();
        assert_eq!(custom[1], "best[height<=720]");
    }
}

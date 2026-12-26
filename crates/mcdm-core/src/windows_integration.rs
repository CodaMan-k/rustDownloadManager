use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;
use sha2::{Digest, Sha256};

use crate::models::BrowserExtensionStatus;
use crate::settings::default_download_dir;

pub const NATIVE_HOST_NAME: &str = "com.mesutcevik.mcdownloadmanager";
pub const FIREFOX_ADDON_ID: &str = "mc-download-manager@mstcvk.github.io";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserKind {
    Chrome,
    Edge,
    Brave,
    Opera,
    Firefox,
}

impl BrowserKind {
    pub const ALL: [Self; 5] = [
        Self::Chrome,
        Self::Edge,
        Self::Brave,
        Self::Opera,
        Self::Firefox,
    ];

    pub fn from_id(id: &str) -> Option<Self> {
        match id.to_ascii_lowercase().as_str() {
            "chrome" => Some(Self::Chrome),
            "edge" => Some(Self::Edge),
            "brave" => Some(Self::Brave),
            "opera" => Some(Self::Opera),
            "firefox" => Some(Self::Firefox),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Edge => "edge",
            Self::Brave => "brave",
            Self::Opera => "opera",
            Self::Firefox => "firefox",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Chrome => "Google Chrome",
            Self::Edge => "Microsoft Edge",
            Self::Brave => "Brave",
            Self::Opera => "Opera",
            Self::Firefox => "Mozilla Firefox",
        }
    }

    pub fn is_chromium(self) -> bool {
        self != Self::Firefox
    }

    pub fn extensions_url(self) -> &'static str {
        match self {
            Self::Chrome => "chrome://extensions",
            Self::Edge => "edge://extensions",
            Self::Brave => "brave://extensions",
            Self::Opera => "opera://extensions",
            Self::Firefox => "about:debugging#/runtime/this-firefox",
        }
    }

    pub fn plugin_folder(self) -> PathBuf {
        default_download_dir()
            .join("MC Download Manager")
            .join("Browser Plugins")
            .join(self.display_name())
    }

    pub fn executable_candidates(self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let pf = std::env::var_os("ProgramFiles").map(PathBuf::from);
        let pf86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);

        let rels: &[&str] = match self {
            Self::Chrome => &["Google\\Chrome\\Application\\chrome.exe"],
            Self::Edge => &["Microsoft\\Edge\\Application\\msedge.exe"],
            Self::Brave => &["BraveSoftware\\Brave-Browser\\Application\\brave.exe"],
            Self::Opera => &[
                "Programs\\Opera\\opera.exe",
                "Programs\\Opera\\launcher.exe",
                "Opera\\launcher.exe",
                "Opera\\opera.exe",
            ],
            Self::Firefox => &["Mozilla Firefox\\firefox.exe"],
        };

        for root in [pf, pf86, local].into_iter().flatten() {
            for rel in rels {
                out.push(root.join(rel));
            }
        }
        out
    }

    pub fn find_executable(self) -> Option<PathBuf> {
        self.executable_candidates()
            .into_iter()
            .find(|p| p.is_file())
    }

    pub fn is_installed(self) -> bool {
        self.find_executable().is_some()
    }
}

/// Chromium computes an unpacked extension ID from the first 128 bits of SHA-256(path),
/// mapping hex digits `0-f` to `a-p`.
pub fn unpacked_extension_id(path: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(32);
    for byte in &digest[..16] {
        let hi = (byte >> 4) & 0x0f;
        let lo = byte & 0x0f;
        out.push((b'a' + hi) as char);
        out.push((b'a' + lo) as char);
    }
    out
}

pub fn is_valid_chromium_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

fn load_reported_ids(data_dir: &Path) -> BTreeSet<String> {
    let path = data_dir.join("extension_ids.json");
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .map(|v| v.into_iter().filter(|id| is_valid_chromium_id(id)).collect())
        .unwrap_or_default()
}

fn save_reported_ids(data_dir: &Path, ids: &BTreeSet<String>) -> io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let path = data_dir.join("extension_ids.json");
    let vec: Vec<&String> = ids.iter().collect();
    fs::write(path, serde_json::to_vec_pretty(&vec).unwrap_or_default())
}

pub fn note_extension_id(data_dir: &Path, id: &str) {
    let normalized = id.to_ascii_lowercase();
    if !is_valid_chromium_id(&normalized) {
        return;
    }
    let mut ids = load_reported_ids(data_dir);
    if ids.insert(normalized) {
        let _ = save_reported_ids(data_dir, &ids);
        let _ = register_native_host(data_dir);
    }
}

pub fn allowed_chromium_ids(data_dir: &Path) -> Vec<String> {
    let mut ids = load_reported_ids(data_dir);
    for kind in BrowserKind::ALL {
        if kind.is_chromium() {
            let folder = kind.plugin_folder().to_string_lossy().to_string();
            ids.insert(unpacked_extension_id(&folder));
            // Also register lowercase/forward-slash variant in case Chrome hashes normalized path.
            ids.insert(unpacked_extension_id(&folder.replace('/', "\\")));
        }
    }
    ids.into_iter().collect()
}

pub fn locate_native_host_binary() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join(if cfg!(windows) {
                "mcdm-native-host.exe"
            } else {
                "mcdm-native-host"
            });
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Write Native Messaging Host manifests and register them in HKCU for Windows browsers.
pub fn register_native_host(data_dir: &Path) -> io::Result<()> {
    let Some(host_bin) = locate_native_host_binary() else {
        return Ok(());
    };
    let manifest_dir = data_dir.join("native-host");
    fs::create_dir_all(&manifest_dir)?;

    let chromium_origins: Vec<String> = allowed_chromium_ids(data_dir)
        .into_iter()
        .map(|id| format!("chrome-extension://{id}/"))
        .collect();

    let chromium_manifest = json!({
        "name": NATIVE_HOST_NAME,
        "description": "MC Download Manager launcher",
        "path": host_bin.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": chromium_origins,
    });
    let chromium_path = manifest_dir.join(format!("{NATIVE_HOST_NAME}-chromium.json"));
    fs::write(
        &chromium_path,
        serde_json::to_vec_pretty(&chromium_manifest).unwrap_or_default(),
    )?;

    let firefox_manifest = json!({
        "name": NATIVE_HOST_NAME,
        "description": "MC Download Manager launcher",
        "path": host_bin.to_string_lossy(),
        "type": "stdio",
        "allowed_extensions": [FIREFOX_ADDON_ID],
    });
    let firefox_path = manifest_dir.join(format!("{NATIVE_HOST_NAME}-firefox.json"));
    fs::write(
        &firefox_path,
        serde_json::to_vec_pretty(&firefox_manifest).unwrap_or_default(),
    )?;

    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let chromium_keys = [
            format!("Software\\Google\\Chrome\\NativeMessagingHosts\\{NATIVE_HOST_NAME}"),
            format!("Software\\Microsoft\\Edge\\NativeMessagingHosts\\{NATIVE_HOST_NAME}"),
            format!("Software\\BraveSoftware\\Brave-Browser\\NativeMessagingHosts\\{NATIVE_HOST_NAME}"),
            format!("Software\\Chromium\\NativeMessagingHosts\\{NATIVE_HOST_NAME}"),
        ];
        for key_path in chromium_keys {
            if let Ok((key, _)) = hkcu.create_subkey(&key_path) {
                let _ = key.set_value("", &chromium_path.to_string_lossy().to_string());
            }
        }
        let ff_key_path = format!("Software\\Mozilla\\NativeMessagingHosts\\{NATIVE_HOST_NAME}");
        if let Ok((key, _)) = hkcu.create_subkey(&ff_key_path) {
            let _ = key.set_value("", &firefox_path.to_string_lossy().to_string());
        }
    }

    Ok(())
}

pub fn set_launch_at_login(enabled: bool) -> io::Result<()> {
    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let run_path = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
        if enabled {
            let exe = std::env::current_exe()?;
            let value = format!("\"{}\" --background", exe.to_string_lossy());
            let (key, _) = hkcu.create_subkey(run_path)?;
            key.set_value("rustDownloadManager", &value)?;
        } else if let Ok(key) = hkcu.open_subkey_with_flags(run_path, KEY_SET_VALUE) {
            let _ = key.delete_value("rustDownloadManager");
            let _ = key.delete_value("MCDownloadManager");
        }
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

pub fn prepare_extension_files(
    browser: BrowserKind,
    source_ext_dir: &Path,
    data_dir: &Path,
) -> io::Result<PathBuf> {
    let target = browser.plugin_folder();
    copy_dir_recursive(source_ext_dir, &target)?;
    let _ = register_native_host(data_dir);
    Ok(target)
}

pub fn files_prepared(browser: BrowserKind) -> bool {
    browser.plugin_folder().join("manifest.json").is_file()
}

pub fn open_extensions_page(browser: BrowserKind) -> io::Result<()> {
    let url = browser.extensions_url();
    let Some(exe) = browser.find_executable() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("{} not found", browser.display_name()),
        ));
    };
    Command::new(exe).arg(url).spawn()?;
    Ok(())
}

pub fn open_folder_in_explorer(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        Command::new("explorer.exe").arg(path).spawn()?;
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}

pub fn reveal_file_in_explorer(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        if path.exists() {
            Command::new("explorer.exe")
                .arg("/select,")
                .arg(path)
                .spawn()?;
        } else if let Some(parent) = path.parent() {
            Command::new("explorer.exe").arg(parent).spawn()?;
        }
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}

pub fn open_file_default(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        Command::new("cmd")
            .args(["/C", "start", "", &path.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}

/// Safely open an HTTP(S) URL in the user's default browser without shell escaping issues.
pub fn open_url_in_browser(url: &str) -> io::Result<()> {
    if !crate::models::is_valid_http_url(url) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Only http/https URLs can be opened in browser",
        ));
    }
    #[cfg(windows)]
    {
        Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()?;
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        Ok(())
    }
}

pub fn browsers_status(
    connections: &std::collections::HashMap<String, chrono::DateTime<chrono::Utc>>,
    versions: &std::collections::HashMap<String, String>,
) -> Vec<BrowserExtensionStatus> {
    let now = chrono::Utc::now();
    BrowserKind::ALL
        .into_iter()
        .map(|b| {
            let last_seen = connections.get(b.id()).copied();
            let connected = last_seen
                .map(|t| (now - t).num_seconds() < 120)
                .unwrap_or(false);
            BrowserExtensionStatus {
                id: b.id().to_string(),
                name: b.display_name().to_string(),
                installed: b.is_installed(),
                connected,
                last_seen,
                extension_version: versions.get(b.id()).cloned().filter(|v| !v.is_empty()),
                files_prepared: files_prepared(b),
                plugin_folder: b.plugin_folder(),
                extensions_url: b.extensions_url().to_string(),
                is_firefox: b == BrowserKind::Firefox,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacked_extension_id_format_is_valid() {
        let id = unpacked_extension_id("C:\\Users\\Test\\Downloads\\MC Download Manager\\Browser Plugins\\Google Chrome");
        assert_eq!(id.len(), 32);
        assert!(is_valid_chromium_id(&id));
        assert!(!is_valid_chromium_id("INVALID"));
        assert!(!is_valid_chromium_id("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"));
    }
}

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn tools_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("tools")
}

pub fn user_ytdlp_path(data_dir: &Path) -> PathBuf {
    tools_dir(data_dir).join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" })
}

fn exe_sibling_tool(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let p = dir.join("tools").join(name);
    if p.is_file() {
        Some(p)
    } else {
        None
    }
}

pub fn locate_ytdlp(custom: &str, data_dir: &Path) -> Option<PathBuf> {
    let custom_trimmed = custom.trim();
    if !custom_trimmed.is_empty() {
        let p = PathBuf::from(custom_trimmed);
        if p.is_file() {
            return Some(p);
        }
    }
    let user = user_ytdlp_path(data_dir);
    if user.is_file() {
        return Some(user);
    }
    let bin = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
    if let Some(sib) = exe_sibling_tool(bin) {
        return Some(sib);
    }
    which::which("yt-dlp").ok()
}

pub fn locate_ffmpeg(data_dir: &Path) -> Option<PathBuf> {
    let bin = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let local = tools_dir(data_dir).join(bin);
    if local.is_file() {
        return Some(local);
    }
    if let Some(sib) = exe_sibling_tool(bin) {
        return Some(sib);
    }
    which::which("ffmpeg").ok()
}

pub fn locate_deno(data_dir: &Path) -> Option<PathBuf> {
    let bin = if cfg!(windows) { "deno.exe" } else { "deno" };
    let local = tools_dir(data_dir).join(bin);
    if local.is_file() {
        return Some(local);
    }
    if let Some(sib) = exe_sibling_tool(bin) {
        return Some(sib);
    }
    if let Some(home) = directories::UserDirs::new() {
        let deno_home = home.home_dir().join(".deno").join("bin").join(bin);
        if deno_home.is_file() {
            return Some(deno_home);
        }
    }
    which::which("deno").ok()
}

/// Find a JavaScript runtime supported by yt-dlp for YouTube EJS challenge solving.
/// Prefers `deno`, then falls back to `node` and `bun`.
pub fn locate_js_runtime(data_dir: &Path) -> Option<(&'static str, PathBuf)> {
    if let Some(deno) = locate_deno(data_dir) {
        return Some(("deno", deno));
    }
    if let Ok(node) = which::which("node") {
        return Some(("node", node));
    }
    if let Ok(bun) = which::which("bun") {
        return Some(("bun", bun));
    }
    None
}

pub fn is_youtube_url(url_str: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url_str) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    ["youtube.com", "youtu.be", "youtube-nocookie.com"]
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

/// YouTube rejects signed-in clients picked by yt-dlp when cookies are passed in some cases
/// ("The page needs to be reloaded", or downgrading to storyboard-only / unavailable formats).
pub fn is_signed_in_client_failure(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("page needs to be reloaded")
        || lower.contains("only images are available")
        || lower.contains("requested format is not available")
}

#[derive(Debug, Clone)]
pub struct VideoProgress {
    pub downloaded: u64,
    pub total: i64,
    pub speed: f64,
}

pub struct VideoDownloadConfig {
    pub executable: PathBuf,
    pub url: String,
    pub output_dir: PathBuf,
    pub format_args: Vec<String>,
    pub headers: HashMap<String, String>,
    pub cookie_file: Option<PathBuf>,
    pub use_cookies: bool,
    pub data_dir: PathBuf,
}

pub fn parse_dmp_line(line: &str) -> Option<VideoProgress> {
    let rest = line.strip_prefix("DMP|")?;
    let parts: Vec<&str> = rest.split('|').collect();
    if parts.len() < 4 {
        return None;
    }
    let parse_i64 = |s: &str| -> i64 { s.trim().parse::<f64>().ok().map(|v| v as i64).unwrap_or(-1) };
    let downloaded = parse_i64(parts[0]).max(0) as u64;
    let mut total = parse_i64(parts[1]);
    if total <= 0 {
        total = parse_i64(parts[2]);
    }
    let speed = parts[3].trim().parse::<f64>().ok().unwrap_or(0.0).max(0.0);
    Some(VideoProgress {
        downloaded,
        total,
        speed,
    })
}

fn detect_stage(line: &str) -> Option<&'static str> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("[merger]") || lower.contains("merging formats") {
        Some("Merging formats…")
    } else if lower.contains("[extractaudio]") {
        Some("Extracting audio…")
    } else if lower.contains("[download] destination:") {
        Some("Downloading stream…")
    } else if lower.starts_with("mcfmt|") {
        Some("Starting download…")
    } else {
        None
    }
}

pub async fn run_video_download<FProg, FLine, FStage>(
    config: VideoDownloadConfig,
    cancel: CancellationToken,
    on_progress: FProg,
    on_line: FLine,
    on_stage: FStage,
) -> Result<Option<PathBuf>, String>
where
    FProg: Fn(VideoProgress) + Send + Sync + 'static,
    FLine: Fn(&str) + Send + Sync + 'static,
    FStage: Fn(&str) + Send + Sync + 'static,
{
    tokio::fs::create_dir_all(&config.output_dir)
        .await
        .map_err(|e| format!("Could not create output folder: {e}"))?;

    let output_template = config
        .output_dir
        .join("%(title).150B [%(id)s].%(ext)s")
        .to_string_lossy()
        .to_string();

    let mut args = vec![
        "--newline".to_string(),
        "--no-playlist".to_string(),
        "--no-colors".to_string(),
        "--progress".to_string(),
        "--no-simulate".to_string(),
        "--no-mtime".to_string(),
        "--no-quiet".to_string(),
        "-N".to_string(),
        "4".to_string(),
        "-o".to_string(),
        output_template,
        "--progress-template".to_string(),
        "download:DMP|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s".to_string(),
        "--print".to_string(),
        "after_move:filepath".to_string(),
        "--print".to_string(),
        "before_dl:MCFMT|%(resolution)s|%(ext)s|%(vcodec)s|%(acodec)s|%(filesize_approx)s|%(format_id)s|%(duration)s".to_string(),
    ];
    args.extend(config.format_args);

    if let Some(ff) = locate_ffmpeg(&config.data_dir) {
        args.push("--ffmpeg-location".into());
        args.push(ff.to_string_lossy().to_string());
    }
    if let Some(ua) = config.headers.get("User-Agent").or_else(|| config.headers.get("user-agent")) {
        if !ua.is_empty() {
            args.push("--user-agent".into());
            args.push(ua.clone());
        }
    }
    if let Some(referer) = config.headers.get("Referer").or_else(|| config.headers.get("referer")) {
        if !referer.is_empty() {
            args.push("--referer".into());
            args.push(referer.clone());
        }
    }
    if config.use_cookies {
        if let Some(cf) = &config.cookie_file {
            if cf.is_file() {
                args.push("--cookies".into());
                args.push(cf.to_string_lossy().to_string());
            }
        }
    }
    if let Some((runtime_name, runtime_path)) = locate_js_runtime(&config.data_dir) {
        args.push("--js-runtimes".into());
        args.push(format!("{runtime_name}:{}", runtime_path.to_string_lossy()));
        args.push("--remote-components".into());
        args.push("ejs:github".into());
    }
    args.push(config.url.clone());

    let mut cmd = Command::new(&config.executable);
    cmd.args(&args)
        .current_dir(&config.output_dir)
        .env("PYTHONIOENCODING", "utf-8")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start yt-dlp: {e}"))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let final_path: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
    let last_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let on_progress = Arc::new(on_progress);
    let on_line = Arc::new(on_line);
    let on_stage = Arc::new(on_stage);

    let fp_out = final_path.clone();
    let prog_out = on_progress.clone();
    let line_out = on_line.clone();
    let stage_out = on_stage.clone();
    let out_task = tokio::spawn(async move {
        if let Some(out) = stdout {
            let mut lines = BufReader::new(out).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(p) = parse_dmp_line(trimmed) {
                    prog_out(p);
                    continue;
                }
                if let Some(stage) = detect_stage(trimmed) {
                    stage_out(stage);
                }
                let candidate = Path::new(trimmed);
                if candidate.is_absolute() && candidate.is_file() {
                    *fp_out.lock().unwrap() = Some(candidate.to_path_buf());
                }
                line_out(trimmed);
            }
        }
    });

    let err_store = last_error.clone();
    let line_err = on_line.clone();
    let stage_err = on_stage.clone();
    let err_task = tokio::spawn(async move {
        if let Some(err) = stderr {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(stage) = detect_stage(trimmed) {
                    stage_err(stage);
                }
                if trimmed.starts_with("ERROR") {
                    *err_store.lock().unwrap() = Some(trimmed.to_string());
                }
                line_err(trimmed);
            }
        }
    });

    let status = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            let _ = out_task.await;
            let _ = err_task.await;
            return Err("cancelled".to_string());
        }
        res = child.wait() => res.map_err(|e| format!("yt-dlp wait failed: {e}"))?,
    };

    let _ = out_task.await;
    let _ = err_task.await;

    if status.success() {
        Ok(final_path.lock().unwrap().clone())
    } else {
        let code = status.code().unwrap_or(-1);
        let msg = last_error
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| format!("yt-dlp exited with code {code}"));
        Err(msg)
    }
}

pub async fn get_ytdlp_version(executable: &Path) -> Option<String> {
    let mut cmd = Command::new(executable);
    cmd.arg("--version").stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if v.is_empty() { None } else { Some(v) }
}

pub async fn update_ytdlp(data_dir: &Path) -> Result<String, String> {
    let url = if cfg!(windows) {
        "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe"
    } else {
        "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp"
    };
    let dir = tools_dir(data_dir);
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("Could not create tools dir: {e}"))?;
    let dest = user_ytdlp_path(data_dir);
    let tmp = dir.join(if cfg!(windows) { "yt-dlp.exe.tmp" } else { "yt-dlp.tmp" });

    let client = reqwest::Client::builder()
        .user_agent("MC-Download-Manager-Windows")
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub returned HTTP {}", resp.status()));
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    tokio::fs::write(&tmp, &bytes)
        .await
        .map_err(|e| format!("Failed writing yt-dlp: {e}"))?;
    if dest.exists() {
        let _ = tokio::fs::remove_file(&dest).await;
    }
    tokio::fs::rename(&tmp, &dest)
        .await
        .map_err(|e| format!("Failed replacing yt-dlp: {e}"))?;
    get_ytdlp_version(&dest)
        .await
        .ok_or_else(|| "Downloaded yt-dlp but failed to read version".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dmp_progress_lines() {
        let p = parse_dmp_line("DMP|1048576|4194304|NA|524288.5").unwrap();
        assert_eq!(p.downloaded, 1_048_576);
        assert_eq!(p.total, 4_194_304);
        assert!((p.speed - 524_288.5).abs() < 0.1);

        let est = parse_dmp_line("DMP|500|NA|2000|100").unwrap();
        assert_eq!(est.total, 2000);
        assert!(parse_dmp_line("unrelated output").is_none());
    }

    #[test]
    fn identifies_youtube_urls() {
        assert!(is_youtube_url("https://www.youtube.com/watch?v=abc"));
        assert!(is_youtube_url("https://youtu.be/abc"));
        assert!(!is_youtube_url("https://vimeo.com/123"));
    }

    #[test]
    fn detects_signed_in_youtube_failures() {
        assert!(is_signed_in_client_failure("ERROR: The page needs to be reloaded."));
        assert!(is_signed_in_client_failure(
            "ERROR: [youtube] -c3Fw5igK7Y: Requested format is not available. Use --list-formats for a list of available formats"
        ));
        assert!(is_signed_in_client_failure("WARNING: Only images are available for download."));
        assert!(!is_signed_in_client_failure("HTTP Error 404: Not Found"));
    }
}

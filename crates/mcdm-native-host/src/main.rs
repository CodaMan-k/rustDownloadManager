use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const MAX_MESSAGE_BYTES: usize = 1 << 20; // 1 MiB

fn read_message(reader: &mut impl Read) -> io::Result<Option<Value>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len == 0 || len > MAX_MESSAGE_BYTES {
        return Ok(None);
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let value: Value = serde_json::from_slice(&body)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(value))
}

fn write_message(writer: &mut impl Write, value: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(value)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let len = (body.len() as u32).to_le_bytes();
    writer.write_all(&len)?;
    writer.write_all(&body)?;
    writer.flush()
}

fn app_executable_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let candidates: &[&str] = if cfg!(windows) {
        &["rustDownloadManager.exe", "mcdm-app.exe"]
    } else {
        &["rustDownloadManager", "mcdm-app"]
    };
    for name in candidates {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn launch_app() -> bool {
    let Some(app_path) = app_executable_path() else {
        return false;
    };
    let mut cmd = Command::new(app_path);
    cmd.arg("--background")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS (0x8) | CREATE_NEW_PROCESS_GROUP (0x200)
        cmd.creation_flags(0x0000_0208);
    }
    cmd.spawn().is_ok()
}

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();

    while let Ok(Some(msg)) = read_message(&mut reader) {
        let action = msg.get("action").and_then(|v| v.as_str()).unwrap_or("");
        let resp = match action {
            "ping" => json!({ "ok": true }),
            "launchApp" => json!({ "ok": launch_app() }),
            _ => json!({ "ok": false, "error": "unknown action" }),
        };
        if write_message(&mut writer, &resp).is_err() {
            break;
        }
    }
}

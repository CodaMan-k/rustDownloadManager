pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 || val >= 100.0 {
        format!("{val:.0} {}", UNITS[idx])
    } else {
        format!("{val:.1} {}", UNITS[idx])
    }
}

pub fn format_total_or_recv(recv: u64, total: i64, completed: bool) -> String {
    if total > 0 {
        if completed {
            format_bytes(total as u64)
        } else {
            format!("{} / {}", format_bytes(recv), format_bytes(total as u64))
        }
    } else if recv > 0 {
        format_bytes(recv)
    } else {
        "-".to_string()
    }
}

pub fn format_speed(bytes_per_sec: f64) -> String {
    if bytes_per_sec <= 1.0 || !bytes_per_sec.is_finite() {
        "-".to_string()
    } else {
        format!("{}/s", format_bytes(bytes_per_sec as u64))
    }
}

pub fn format_eta(seconds: Option<f64>) -> String {
    let Some(s) = seconds.filter(|v| v.is_finite() && *v >= 0.0) else {
        return "-".to_string();
    };
    let s = s.round() as u64;
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {}s", s / 60, s % 60)
    } else {
        format!("{}h {}m", s / 3600, (s % 3600) / 60)
    }
}

pub fn format_percent(progress: f64) -> String {
    let pct = (progress * 100.0).clamp(0.0, 100.0);
    if pct == 0.0 || pct >= 100.0 {
        format!("{pct:.0}%")
    } else {
        format!("{pct:.1}%")
    }
}

pub fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(3)).collect();
        out.push_str("...");
        out
    }
}

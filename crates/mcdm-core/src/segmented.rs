use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT_ENCODING, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE};
use reqwest::{Client, StatusCode};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::models::{sanitize_file_name, SegmentInfo};

const CREDENTIAL_HEADERS: &[&str] = &["cookie", "authorization", "proxy-authorization"];
const MIN_SEGMENT_SIZE: u64 = 512 * 1024;
const MAX_ATTEMPTS: u32 = 12;
const WRITE_BUFFER_BYTES: usize = 1024 * 1024; // 1 MiB (optimal speed/RAM sweet spot from benchmark)
const CHUNK_IDLE_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub total_bytes: i64,
    pub supports_ranges: bool,
    pub suggested_file_name: Option<String>,
    pub content_type: Option<String>,
    pub final_url: String,
}

#[derive(Debug, Clone)]
pub struct SegmentedConfig {
    pub url: String,
    pub headers: HashMap<String, String>,
    pub part_path: PathBuf,
    pub segment_count: u8,
    pub resume_segments: Vec<SegmentInfo>,
    pub resume_total: i64,
}

#[derive(Debug, Clone)]
pub struct ProgressUpdate {
    pub received: u64,
    pub segments: Vec<SegmentInfo>,
    pub total_bytes: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("cancelled")]
    Cancelled,
    #[error("Server returned HTTP {0}")]
    HttpStatus(u16),
    #[error("{0}")]
    Message(String),
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme().eq_ignore_ascii_case(b.scheme())
        && a.host_str().map(str::to_ascii_lowercase) == b.host_str().map(str::to_ascii_lowercase)
        && a.port_or_known_default() == b.port_or_known_default()
}

fn is_throttle(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500 | 502 | 503 | 504)
}

pub fn make_segments(total: u64, count: usize) -> Vec<SegmentInfo> {
    let count = count.max(1);
    let size = total / (count as u64);
    (0..count)
        .map(|i| {
            let start = (i as u64) * size;
            let end = if i == count - 1 {
                total - 1
            } else {
                start + size - 1
            };
            SegmentInfo {
                start,
                end,
                received: 0,
            }
        })
        .collect()
}

/// Parse filename from Content-Disposition header (supports RFC 5987 `filename*=` and `filename=`).
pub fn parse_content_disposition_filename(header: &str) -> Option<String> {
    for part in header.split(';') {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("filename*=") {
            let val = trimmed["filename*=".len()..].trim().trim_matches('"');
            let encoded = if let Some((_, rest)) = val.split_once("''") {
                rest
            } else {
                val
            };
            let decoded = percent_encoding::percent_decode_str(encoded)
                .decode_utf8_lossy()
                .to_string();
            let clean = sanitize_file_name(&decoded);
            if !clean.is_empty() && clean != "download" {
                return Some(clean);
            }
        }
    }
    for part in header.split(';') {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("filename=") {
            let val = trimmed["filename=".len()..].trim().trim_matches('"');
            let decoded = percent_encoding::percent_decode_str(val)
                .decode_utf8_lossy()
                .to_string();
            let clean = sanitize_file_name(&decoded);
            if !clean.is_empty() && clean != "download" {
                return Some(clean);
            }
        }
    }
    None
}

fn parse_content_range_total(header: &str) -> Option<i64> {
    let (_, total_part) = header.rsplit_once('/')?;
    let trimmed = total_part.trim();
    if trimmed == "*" {
        return None;
    }
    trimmed.parse::<i64>().ok().filter(|&n| n >= 0)
}

fn build_headers(
    raw: &HashMap<String, String>,
    allow_credentials: bool,
    range: Option<&str>,
) -> HeaderMap {
    let mut map = HeaderMap::new();
    let mut has_ua = false;
    for (k, v) in raw {
        let kl = k.to_ascii_lowercase();
        if !allow_credentials && CREDENTIAL_HEADERS.contains(&kl.as_str()) {
            continue;
        }
        if kl == "user-agent" && !v.trim().is_empty() {
            has_ua = true;
        }
        if let (Ok(name), Ok(val)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
            map.insert(name, val);
        }
    }
    if !has_ua {
        map.insert(
            reqwest::header::USER_AGENT,
            HeaderValue::from_static(DEFAULT_USER_AGENT),
        );
    }
    map.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    if let Some(r) = range {
        if let Ok(val) = HeaderValue::from_str(r) {
            map.insert(RANGE, val);
        }
    }
    map
}

fn build_client() -> Result<Client, DownloadError> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .http1_only()
        .connect_timeout(Duration::from_secs(15))
        .pool_max_idle_per_host(32)
        .tcp_nodelay(true)
        .build()
        .map_err(|e| DownloadError::Message(format!("Failed to initialize HTTP client: {e}")))
}

/// Performs a GET following up to 10 redirects manually, stripping credential headers
/// (`Cookie`, `Authorization`, `Proxy-Authorization`) whenever origin changes.
async fn send_following_redirects(
    client: &Client,
    original_url: &Url,
    start_url: &Url,
    raw_headers: &HashMap<String, String>,
    range: Option<&str>,
) -> Result<reqwest::Response, DownloadError> {
    let mut current = start_url.clone();
    for _ in 0..10 {
        let allow_creds = same_origin(original_url, &current);
        let headers = build_headers(raw_headers, allow_creds, range);
        let resp = client
            .get(current.clone())
            .headers(headers)
            .send()
            .await
            .map_err(|e| DownloadError::Message(e.to_string()))?;

        if resp.status().is_redirection() {
            if let Some(loc) = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) {
                let next = current
                    .join(loc)
                    .map_err(|e| DownloadError::Message(format!("Invalid redirect URL: {e}")))?;
                current = next;
                continue;
            }
        }
        return Ok(resp);
    }
    Err(DownloadError::Message("Too many redirects".into()))
}

fn open_part_file(path: &PathBuf, create: bool, preallocate: Option<u64>) -> Result<File, DownloadError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| DownloadError::Message(format!("Could not create folder: {e}")))?;
    }
    let file = OpenOptions::new()
        .create(create || !path.exists())
        .write(true)
        .truncate(create)
        .open(path)
        .map_err(|e| DownloadError::Message(format!("Could not create file: {e}")))?;
    if let Some(len) = preallocate {
        file.set_len(len)
            .map_err(|e| DownloadError::Message(format!("Could not preallocate file: {e}")))?;
    }
    Ok(file)
}

fn probe_from_response(resp: &reqwest::Response) -> ProbeResult {
    let status = resp.status();
    let mut total: i64 = -1;
    let mut ranges = false;

    if status == StatusCode::PARTIAL_CONTENT {
        if let Some(cr) = resp.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok()) {
            if let Some(t) = parse_content_range_total(cr) {
                total = t;
                ranges = true;
            }
        }
    } else {
        if let Some(cl) = resp
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<i64>().ok())
        {
            total = cl;
        }
        let accept_ranges = resp
            .headers()
            .get(reqwest::header::ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        ranges = total > 0 && accept_ranges.contains("bytes");
    }

    let suggested_file_name = resp
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_disposition_filename);

    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(';').next().unwrap_or("").trim().to_string());

    ProbeResult {
        total_bytes: total,
        supports_ranges: ranges,
        suggested_file_name,
        content_type,
        final_url: resp.url().to_string(),
    }
}

enum SegEvent {
    Progress { index: usize, delta: u64 },
    Done { index: usize },
    Throttle { index: usize, status: u16 },
    FallbackSingle,
    Retry { index: usize, error: String },
    Fatal(DownloadError),
}

/// Runs a multi-connection HTTP Range download (with resume, adaptive throttling, and single-stream fallback).
pub async fn run_segmented_download<FProbe, FProg>(
    config: SegmentedConfig,
    cancel: CancellationToken,
    on_probe: FProbe,
    on_progress: FProg,
) -> Result<(), DownloadError>
where
    FProbe: Fn(ProbeResult) + Send + Sync + 'static,
    FProg: Fn(ProgressUpdate) + Send + Sync + 'static,
{
    let original_url = Url::parse(&config.url)
        .map_err(|e| DownloadError::Message(format!("Invalid URL: {e}")))?;
    let client = build_client()?;

    let can_resume = config.resume_total > 0
        && !config.resume_segments.is_empty()
        && config.part_path.is_file();

    let (mut request_url, mut segments, mut total_bytes, initial_single_resp) = if can_resume {
        (
            original_url.clone(),
            config.resume_segments.clone(),
            config.resume_total,
            None,
        )
    } else {
        let probe_resp = tokio::select! {
            _ = cancel.cancelled() => return Err(DownloadError::Cancelled),
            res = send_following_redirects(&client, &original_url, &original_url, &config.headers, Some("bytes=0-0")) => res?,
        };
        let status = probe_resp.status();
        if status.is_success() {
            let probe = probe_from_response(&probe_resp);
            let final_url = Url::parse(&probe.final_url).unwrap_or_else(|_| original_url.clone());
            on_probe(probe.clone());
            drop(probe_resp);

            let seg_limit = (config.segment_count.clamp(1, 16)) as usize;
            let count = if probe.supports_ranges && probe.total_bytes > 0 {
                ((probe.total_bytes as u64) / MIN_SEGMENT_SIZE).clamp(1, seg_limit as u64) as usize
            } else {
                1
            };
            if probe.supports_ranges && count > 1 {
                let segs = make_segments(probe.total_bytes as u64, count);
                (final_url, segs, probe.total_bytes, None)
            } else {
                (final_url, Vec::new(), probe.total_bytes, None)
            }
        } else if !is_throttle(status.as_u16()) {
            // Range probe refused (signed URL / anti-DM check): fall back once to plain GET.
            drop(probe_resp);
            let single_resp = tokio::select! {
                _ = cancel.cancelled() => return Err(DownloadError::Cancelled),
                res = send_following_redirects(&client, &original_url, &original_url, &config.headers, None) => res?,
            };
            if !single_resp.status().is_success() {
                return Err(DownloadError::HttpStatus(single_resp.status().as_u16()));
            }
            let probe = probe_from_response(&single_resp);
            let final_url = Url::parse(&probe.final_url).unwrap_or_else(|_| original_url.clone());
            on_probe(probe.clone());
            (final_url, Vec::new(), probe.total_bytes, Some(single_resp))
        } else {
            return Err(DownloadError::HttpStatus(status.as_u16()));
        }
    };

    // Multi-segment path.
    if !segments.is_empty() && total_bytes > 0 {
        let file = if can_resume {
            open_part_file(&config.part_path, false, None)?
        } else {
            open_part_file(&config.part_path, true, Some(total_bytes as u64))?
        };
        let file = Arc::new(Mutex::new(file));

        let (tx, mut rx) = mpsc::unbounded_channel::<SegEvent>();
        let mut pending: VecDeque<usize> = segments
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.is_done())
            .map(|(i, _)| i)
            .collect();
        if pending.is_empty() {
            drop(file);
            let total_received: u64 = segments.iter().map(|s| s.received).sum();
            on_progress(ProgressUpdate {
                received: total_received,
                segments,
                total_bytes: Some(total_bytes),
            });
            return Ok(());
        }

        let mut active_limit = config.segment_count.clamp(1, 16) as usize;
        let mut in_flight: usize = 0;
        let mut retries: HashMap<usize, u32> = HashMap::new();
        let mut throttled_until = Instant::now();
        let mut last_report = Instant::now() - Duration::from_secs(1);
        let seg_cancel = cancel.child_token();

        let result = loop {
            // Fill available slots if not throttled.
            let now = Instant::now();
            if now >= throttled_until {
                while in_flight < active_limit {
                    let Some(idx) = pending.pop_front() else {
                        break;
                    };
                    if segments[idx].is_done() {
                        continue;
                    }
                    in_flight += 1;
                    let seg = segments[idx].clone();
                    let client_c = client.clone();
                    let orig_c = original_url.clone();
                    let req_c = request_url.clone();
                    let headers_c = config.headers.clone();
                    let file_c = file.clone();
                    let tx_c = tx.clone();
                    let token_c = seg_cancel.clone();

                    tokio::spawn(async move {
                        let range_str = format!("bytes={}-{}", seg.start + seg.received, seg.end);
                        let resp = tokio::select! {
                            _ = token_c.cancelled() => return,
                            r = send_following_redirects(&client_c, &orig_c, &req_c, &headers_c, Some(&range_str)) => r,
                        };
                        let resp = match resp {
                            Ok(r) => r,
                            Err(e) => {
                                let _ = tx_c.send(SegEvent::Retry { index: idx, error: e.to_string() });
                                return;
                            }
                        };

                        let status = resp.status();
                        if status == StatusCode::OK {
                            let _ = tx_c.send(SegEvent::FallbackSingle);
                            return;
                        }
                        if is_throttle(status.as_u16()) {
                            let _ = tx_c.send(SegEvent::Throttle { index: idx, status: status.as_u16() });
                            return;
                        }
                        if status != StatusCode::PARTIAL_CONTENT {
                            if matches!(status.as_u16(), 401 | 403 | 410) {
                                let _ = tx_c.send(SegEvent::FallbackSingle);
                            } else {
                                let _ = tx_c.send(SegEvent::Fatal(DownloadError::HttpStatus(status.as_u16())));
                            }
                            return;
                        }

                        let mut write_offset = seg.start + seg.received;
                        let mut remaining = seg.length().saturating_sub(seg.received);
                        let mut write_buf: Vec<u8> = Vec::with_capacity(WRITE_BUFFER_BYTES);
                        let mut stream = resp.bytes_stream();

                        let flush_buf = |buf: &mut Vec<u8>,
                                         offset: &mut u64,
                                         file_c: &Arc<Mutex<File>>,
                                         tx_c: &mpsc::UnboundedSender<SegEvent>|
                         -> bool {
                            if buf.is_empty() {
                                return true;
                            }
                            let len = buf.len();
                            let write_res = {
                                let mut fh = file_c.lock().unwrap();
                                fh.seek(SeekFrom::Start(*offset))
                                    .and_then(|_| fh.write_all(buf))
                            };
                            if let Err(e) = write_res {
                                let _ = tx_c.send(SegEvent::Fatal(DownloadError::Message(format!(
                                    "Disk write error: {e}"
                                ))));
                                return false;
                            }
                            *offset += len as u64;
                            buf.clear();
                            let _ = tx_c.send(SegEvent::Progress {
                                index: idx,
                                delta: len as u64,
                            });
                            true
                        };

                        loop {
                            let chunk = tokio::select! {
                                _ = token_c.cancelled() => return,
                                c = tokio::time::timeout(CHUNK_IDLE_TIMEOUT, stream.next()) => c,
                            };
                            match chunk {
                                Ok(Some(Ok(bytes))) => {
                                    if remaining == 0 {
                                        break;
                                    }
                                    let to_write = bytes.len().min(remaining as usize);
                                    write_buf.extend_from_slice(&bytes[..to_write]);
                                    remaining -= to_write as u64;
                                    if write_buf.len() >= WRITE_BUFFER_BYTES || remaining == 0 {
                                        if !flush_buf(&mut write_buf, &mut write_offset, &file_c, &tx_c) {
                                            return;
                                        }
                                    }
                                }
                                Ok(Some(Err(e))) => {
                                    if !flush_buf(&mut write_buf, &mut write_offset, &file_c, &tx_c) {
                                        return;
                                    }
                                    let _ = tx_c.send(SegEvent::Retry { index: idx, error: e.to_string() });
                                    return;
                                }
                                Err(_) => {
                                    if !flush_buf(&mut write_buf, &mut write_offset, &file_c, &tx_c) {
                                        return;
                                    }
                                    let _ = tx_c.send(SegEvent::Retry {
                                        index: idx,
                                        error: "Connection idle timeout".into(),
                                    });
                                    return;
                                }
                                Ok(None) => {
                                    if !flush_buf(&mut write_buf, &mut write_offset, &file_c, &tx_c) {
                                        return;
                                    }
                                    break;
                                }
                            }
                        }

                        if remaining == 0 {
                            let _ = tx_c.send(SegEvent::Done { index: idx });
                        } else {
                            let _ = tx_c.send(SegEvent::Retry {
                                index: idx,
                                error: "Stream ended early".into(),
                            });
                        }
                    });
                }
            }

            if in_flight == 0 && pending.is_empty() {
                if segments.iter().all(SegmentInfo::is_done) {
                    break Ok(true);
                }
                break Err(DownloadError::Message("Incomplete segments".into()));
            }

            let sleep_wait = if throttled_until > Instant::now() {
                Some(throttled_until - Instant::now())
            } else {
                None
            };

            let evt = if let Some(dur) = sleep_wait {
                tokio::select! {
                    _ = cancel.cancelled() => {
                        seg_cancel.cancel();
                        break Err(DownloadError::Cancelled);
                    }
                    _ = tokio::time::sleep(dur + Duration::from_millis(25)) => {
                        continue;
                    }
                    e = rx.recv() => e,
                }
            } else {
                tokio::select! {
                    _ = cancel.cancelled() => {
                        seg_cancel.cancel();
                        break Err(DownloadError::Cancelled);
                    }
                    e = rx.recv() => e,
                }
            };

            let Some(evt) = evt else {
                break Err(DownloadError::Message("Segment coordinator stopped unexpectedly".into()));
            };

            match evt {
                SegEvent::Progress { index, delta } => {
                    segments[index].received = segments[index].received.saturating_add(delta);
                    if last_report.elapsed() >= Duration::from_millis(150) {
                        last_report = Instant::now();
                        let received: u64 = segments.iter().map(|s| s.received).sum();
                        on_progress(ProgressUpdate {
                            received,
                            segments: segments.clone(),
                            total_bytes: Some(total_bytes),
                        });
                    }
                }
                SegEvent::Done { index } => {
                    in_flight = in_flight.saturating_sub(1);
                    retries.insert(index, 0);
                    let received: u64 = segments.iter().map(|s| s.received).sum();
                    on_progress(ProgressUpdate {
                        received,
                        segments: segments.clone(),
                        total_bytes: Some(total_bytes),
                    });
                }
                SegEvent::Throttle { index, status } => {
                    active_limit = in_flight.min(active_limit).saturating_sub(1).max(1);
                    in_flight = in_flight.saturating_sub(1);
                    let attempt = retries.entry(index).or_insert(0);
                    *attempt += 1;
                    if *attempt > MAX_ATTEMPTS {
                        seg_cancel.cancel();
                        break Err(DownloadError::HttpStatus(status));
                    }
                    let delay = (1.5 * (*attempt as f64)).min(15.0);
                    throttled_until = Instant::now() + Duration::from_secs_f64(delay);
                    pending.push_front(index);
                }
                SegEvent::Retry { index, error } => {
                    in_flight = in_flight.saturating_sub(1);
                    let attempt = retries.entry(index).or_insert(0);
                    *attempt += 1;
                    if *attempt > MAX_ATTEMPTS {
                        seg_cancel.cancel();
                        break Err(DownloadError::Message(format!(
                            "Segment {} failed: {error}",
                            index + 1
                        )));
                    }
                    let delay = (*attempt as f64).min(10.0);
                    throttled_until = throttled_until.max(Instant::now() + Duration::from_secs_f64(delay));
                    pending.push_back(index);
                }
                SegEvent::FallbackSingle => {
                    seg_cancel.cancel();
                    break Ok(false);
                }
                SegEvent::Fatal(e) => {
                    seg_cancel.cancel();
                    break Err(e);
                }
            }
        };

        // Ensure file handle is flushed and dropped before returning or falling back.
        drop(file);

        match result {
            Ok(true) => {
                let received: u64 = segments.iter().map(|s| s.received).sum();
                on_progress(ProgressUpdate {
                    received,
                    segments,
                    total_bytes: Some(total_bytes),
                });
                return Ok(());
            }
            Ok(false) => {
                // Fall through to single-stream download below.
                segments.clear();
            }
            Err(e) => {
                let received: u64 = segments.iter().map(|s| s.received).sum();
                on_progress(ProgressUpdate {
                    received,
                    segments,
                    total_bytes: Some(total_bytes),
                });
                return Err(e);
            }
        }
    }

    // Single-stream fallback path.
    let resp = match initial_single_resp {
        Some(r) => r,
        None => tokio::select! {
            _ = cancel.cancelled() => return Err(DownloadError::Cancelled),
            res = send_following_redirects(&client, &original_url, &request_url, &config.headers, None) => res?,
        },
    };
    if !resp.status().is_success() {
        return Err(DownloadError::HttpStatus(resp.status().as_u16()));
    }
    request_url = resp.url().clone();
    let _ = request_url;
    if let Some(cl) = resp
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<i64>().ok())
    {
        total_bytes = cl;
    }

    let mut file = std::io::BufWriter::with_capacity(
        WRITE_BUFFER_BYTES,
        open_part_file(&config.part_path, true, None)?,
    );
    let mut received: u64 = 0;
    let mut stream = resp.bytes_stream();
    let mut last_report = Instant::now() - Duration::from_secs(1);

    loop {
        let chunk = tokio::select! {
            _ = cancel.cancelled() => {
                let _ = file.flush();
                drop(file);
                on_progress(ProgressUpdate {
                    received,
                    segments: Vec::new(),
                    total_bytes: if total_bytes > 0 { Some(total_bytes) } else { None },
                });
                return Err(DownloadError::Cancelled);
            }
            c = tokio::time::timeout(CHUNK_IDLE_TIMEOUT, stream.next()) => c,
        };
        match chunk {
            Ok(Some(Ok(bytes))) => {
                file.write_all(&bytes)
                    .map_err(|e| DownloadError::Message(format!("Disk write error: {e}")))?;
                received += bytes.len() as u64;
                if last_report.elapsed() >= Duration::from_millis(150) {
                    last_report = Instant::now();
                    on_progress(ProgressUpdate {
                        received,
                        segments: Vec::new(),
                        total_bytes: if total_bytes > 0 { Some(total_bytes) } else { None },
                    });
                }
            }
            Ok(Some(Err(e))) => {
                drop(file);
                return Err(DownloadError::Message(e.to_string()));
            }
            Err(_) => {
                drop(file);
                return Err(DownloadError::Message("Connection idle timeout".into()));
            }
            Ok(None) => break,
        }
    }

    file.flush()
        .map_err(|e| DownloadError::Message(format!("Disk flush error: {e}")))?;
    drop(file);

    on_progress(ProgressUpdate {
        received,
        segments: Vec::new(),
        total_bytes: if total_bytes > 0 { Some(total_bytes) } else { None },
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::{HeaderMap as AxumHeaders, StatusCode as AxumStatus};
    use axum::response::{IntoResponse, Redirect, Response};
    use axum::routing::get;
    use axum::Router;
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn make_payload(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i.wrapping_mul(31).wrapping_add(i >> 7)) & 0xff) as u8).collect()
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    async fn serve_range(
        State(data): State<Arc<Vec<u8>>>,
        headers: AxumHeaders,
    ) -> Response {
        if let Some(range) = headers.get("range").and_then(|v| v.to_str().ok()) {
            if let Some(spec) = range.strip_prefix("bytes=") {
                let mut parts = spec.split('-');
                let start: usize = parts.next().unwrap_or("0").parse().unwrap_or(0);
                let end: usize = parts
                    .next()
                    .and_then(|s| if s.is_empty() { None } else { s.parse().ok() })
                    .unwrap_or(data.len() - 1)
                    .min(data.len() - 1);
                let body = data[start..=end].to_vec();
                return (
                    AxumStatus::PARTIAL_CONTENT,
                    [
                        ("content-range", format!("bytes {start}-{end}/{}", data.len())),
                        ("accept-ranges", "bytes".to_string()),
                        ("content-disposition", "attachment; filename=\"test-file.bin\"".to_string()),
                    ],
                    body,
                )
                    .into_response();
            }
        }
        (
            AxumStatus::OK,
            [
                ("accept-ranges", "bytes".to_string()),
                ("content-disposition", "attachment; filename=\"test-file.bin\"".to_string()),
            ],
            data.as_ref().clone(),
        )
            .into_response()
    }

    #[test]
    fn parses_content_disposition_variants() {
        assert_eq!(
            parse_content_disposition_filename("attachment; filename=\"hello.zip\""),
            Some("hello.zip".into())
        );
        assert_eq!(
            parse_content_disposition_filename("attachment; filename*=UTF-8''rapor%20%C3%B6zet.pdf"),
            Some("rapor özet.pdf".into())
        );
        assert_eq!(
            parse_content_disposition_filename("attachment; filename=\"bad:name?.exe\""),
            Some("bad_name_.exe".into())
        );
    }

    #[tokio::test]
    async fn downloads_multi_segment_range_exact_sha256() {
        let payload = Arc::new(make_payload(4 * 1024 * 1024));
        let expected_hash = sha256_hex(&payload);
        let app = Router::new().route("/file", get(serve_range)).with_state(payload);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let tmp = tempfile::tempdir().unwrap();
        let part_path = tmp.path().join("test.part");
        let probed = Arc::new(Mutex::new(None::<ProbeResult>));
        let probed_c = probed.clone();

        run_segmented_download(
            SegmentedConfig {
                url: format!("http://{addr}/file"),
                headers: HashMap::new(),
                part_path: part_path.clone(),
                segment_count: 8,
                resume_segments: Vec::new(),
                resume_total: -1,
            },
            CancellationToken::new(),
            move |p| *probed_c.lock().unwrap() = Some(p),
            |_| {},
        )
        .await
        .unwrap();

        let p = probed.lock().unwrap().clone().unwrap();
        assert!(p.supports_ranges);
        assert_eq!(p.suggested_file_name.as_deref(), Some("test-file.bin"));

        let downloaded = std::fs::read(&part_path).unwrap();
        assert_eq!(sha256_hex(&downloaded), expected_hash);
    }

    #[tokio::test]
    async fn resumes_partial_segments_without_redownloading() {
        let payload = Arc::new(make_payload(4 * 1024 * 1024));
        let expected_hash = sha256_hex(&payload);
        let app = Router::new().route("/file", get(serve_range)).with_state(payload.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let tmp = tempfile::tempdir().unwrap();
        let part_path = tmp.path().join("resume.part");
        let mut segs = make_segments(payload.len() as u64, 4);
        // Pre-seed segment 0 as fully downloaded and segment 1 as half downloaded.
        let mut f = File::create(&part_path).unwrap();
        f.set_len(payload.len() as u64).unwrap();
        f.write_all(&payload[segs[0].start as usize..=segs[0].end as usize]).unwrap();
        segs[0].received = segs[0].length();
        let half = segs[1].length() / 2;
        f.seek(SeekFrom::Start(segs[1].start)).unwrap();
        f.write_all(&payload[segs[1].start as usize..(segs[1].start + half) as usize]).unwrap();
        segs[1].received = half;
        drop(f);

        run_segmented_download(
            SegmentedConfig {
                url: format!("http://{addr}/file"),
                headers: HashMap::new(),
                part_path: part_path.clone(),
                segment_count: 4,
                resume_segments: segs,
                resume_total: payload.len() as i64,
            },
            CancellationToken::new(),
            |_| {},
            |_| {},
        )
        .await
        .unwrap();

        let downloaded = std::fs::read(&part_path).unwrap();
        assert_eq!(sha256_hex(&downloaded), expected_hash);
    }

    #[tokio::test]
    async fn adapts_to_429_throttle() {
        let payload = Arc::new(make_payload(2 * 1024 * 1024));
        let expected_hash = sha256_hex(&payload);
        let hits = Arc::new(AtomicUsize::new(0));
        let app = Router::new()
            .route(
                "/file",
                get({
                    let data = payload.clone();
                    let hits = hits.clone();
                    move |headers: AxumHeaders| {
                        let data = data.clone();
                        let hits = hits.clone();
                        async move {
                            let n = hits.fetch_add(1, Ordering::SeqCst);
                            // Throttle first two range segment requests (probe is hit 0).
                            if n == 1 || n == 2 {
                                return (AxumStatus::TOO_MANY_REQUESTS, "slow down").into_response();
                            }
                            serve_range(State(data), headers).await
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let tmp = tempfile::tempdir().unwrap();
        let part_path = tmp.path().join("throttle.part");

        run_segmented_download(
            SegmentedConfig {
                url: format!("http://{addr}/file"),
                headers: HashMap::new(),
                part_path: part_path.clone(),
                segment_count: 4,
                resume_segments: Vec::new(),
                resume_total: -1,
            },
            CancellationToken::new(),
            |_| {},
            |_| {},
        )
        .await
        .unwrap();

        let downloaded = std::fs::read(&part_path).unwrap();
        assert_eq!(sha256_hex(&downloaded), expected_hash);
    }

    #[tokio::test]
    async fn falls_back_to_single_stream_when_range_ignored() {
        let payload = Arc::new(make_payload(512 * 1024));
        let expected_hash = sha256_hex(&payload);
        let app = Router::new().route(
            "/file",
            get({
                let data = payload.clone();
                move || {
                    let d = data.as_ref().clone();
                    async move { (AxumStatus::OK, d).into_response() }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let tmp = tempfile::tempdir().unwrap();
        let part_path = tmp.path().join("single.part");

        run_segmented_download(
            SegmentedConfig {
                url: format!("http://{addr}/file"),
                headers: HashMap::new(),
                part_path: part_path.clone(),
                segment_count: 8,
                resume_segments: Vec::new(),
                resume_total: -1,
            },
            CancellationToken::new(),
            |_| {},
            |_| {},
        )
        .await
        .unwrap();

        let downloaded = std::fs::read(&part_path).unwrap();
        assert_eq!(sha256_hex(&downloaded), expected_hash);
    }

    #[tokio::test]
    async fn strips_credentials_on_cross_origin_redirect() {
        let leaked = Arc::new(Mutex::new(false));
        let leaked_c = leaked.clone();
        let app_b = Router::new().route(
            "/target",
            get(move |headers: AxumHeaders| {
                let leaked_c = leaked_c.clone();
                async move {
                    if headers.contains_key("cookie") || headers.contains_key("authorization") {
                        *leaked_c.lock().unwrap() = true;
                    }
                    (AxumStatus::OK, b"secret-free".to_vec()).into_response()
                }
            }),
        );
        let listener_b = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_b = listener_b.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener_b, app_b).await.unwrap() });

        let app_a = Router::new().route(
            "/start",
            get(move || async move { Redirect::temporary(&format!("http://{addr_b}/target")) }),
        );
        let listener_a = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr_a = listener_a.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener_a, app_a).await.unwrap() });

        let mut headers = HashMap::new();
        headers.insert("Cookie".into(), "session=supersecret".into());
        headers.insert("Authorization".into(), "Bearer tok".into());

        let tmp = tempfile::tempdir().unwrap();
        let part_path = tmp.path().join("redir.part");
        run_segmented_download(
            SegmentedConfig {
                url: format!("http://{addr_a}/start"),
                headers,
                part_path: part_path.clone(),
                segment_count: 4,
                resume_segments: Vec::new(),
                resume_total: -1,
            },
            CancellationToken::new(),
            |_| {},
            |_| {},
        )
        .await
        .unwrap();

        assert!(!*leaked.lock().unwrap(), "Credentials leaked across origins!");
        assert_eq!(std::fs::read(&part_path).unwrap(), b"secret-free");
    }
}

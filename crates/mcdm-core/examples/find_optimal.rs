use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use futures_util::StreamExt;
use mcdm_core::segmented::{make_segments, run_segmented_download, SegmentedConfig};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
struct ThrottledState {
    data: Arc<Vec<u8>>,
    bytes_per_sec_per_conn: usize,
    first_byte_delay_ms: u64,
}

async fn serve_throttled(State(st): State<ThrottledState>, headers: HeaderMap) -> Response {
    if st.first_byte_delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(st.first_byte_delay_ms)).await;
    }
    let total = st.data.len();
    let (start, end, is_partial) = if let Some(r) = headers.get("range").and_then(|v| v.to_str().ok()) {
        if let Some(spec) = r.strip_prefix("bytes=") {
            let mut parts = spec.split('-');
            let s: usize = parts.next().unwrap_or("0").parse().unwrap_or(0);
            let e: usize = parts
                .next()
                .and_then(|x| if x.is_empty() { None } else { x.parse().ok() })
                .unwrap_or(total - 1)
                .min(total - 1);
            (s, e, true)
        } else {
            (0, total - 1, false)
        }
    } else {
        (0, total - 1, false)
    };

    let data = st.data.clone();
    let rate = st.bytes_per_sec_per_conn;
    let chunk_size: usize = 64 * 1024;
    let chunk_interval = if rate > 0 {
        Duration::from_secs_f64(chunk_size as f64 / rate as f64)
    } else {
        Duration::ZERO
    };

    let stream = futures_util::stream::unfold(start, move |pos| {
        let data = data.clone();
        async move {
            if pos > end {
                return None;
            }
            if !chunk_interval.is_zero() {
                tokio::time::sleep(chunk_interval).await;
            }
            let next = (pos + chunk_size).min(end + 1);
            let slice = axum::body::Bytes::copy_from_slice(&data[pos..next]);
            Some((Ok::<_, std::io::Error>(slice), next))
        }
    });

    let body = axum::body::Body::from_stream(stream);
    if is_partial {
        (
            StatusCode::PARTIAL_CONTENT,
            [
                ("content-range", format!("bytes {start}-{end}/{total}")),
                ("content-length", (end - start + 1).to_string()),
                ("accept-ranges", "bytes".to_string()),
            ],
            body,
        )
            .into_response()
    } else {
        (
            StatusCode::OK,
            [
                ("content-length", total.to_string()),
                ("accept-ranges", "bytes".to_string()),
            ],
            body,
        )
            .into_response()
    }
}

fn median(mut vals: Vec<f64>) -> f64 {
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mid = vals.len() / 2;
    if vals.len() % 2 == 0 {
        (vals[mid - 1] + vals[mid]) / 2.0
    } else {
        vals[mid]
    }
}

async fn bench_url(url: &str, seg: u8, runs: usize, out_dir: &PathBuf, label: &str) -> (f64, f64, f64) {
    let mut times = Vec::with_capacity(runs);
    let mut total_bytes: u64 = 0;

    for r in 0..runs {
        let part_path = out_dir.join(format!("{label}-{seg}c-{r}.part"));
        let _ = std::fs::remove_file(&part_path);
        let t0 = Instant::now();
        let res = run_segmented_download(
            SegmentedConfig {
                url: url.to_string(),
                headers: HashMap::new(),
                part_path: part_path.clone(),
                segment_count: seg,
                resume_segments: Vec::new(),
                resume_total: -1,
            },
            CancellationToken::new(),
            |_| {},
            |_| {},
        )
        .await;
        let dt = t0.elapsed().as_secs_f64();
        match res {
            Ok(()) => {
                total_bytes = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
                times.push(dt);
            }
            Err(e) => {
                println!("  [ERR] {label} seg={seg} run={r}: {e}");
            }
        }
        let _ = std::fs::remove_file(&part_path);
    }

    if times.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let med_t = median(times.clone());
    let min_t = times.iter().cloned().fold(f64::INFINITY, f64::min);
    let max_t = times.iter().cloned().fold(0.0_f64, f64::max);
    let mb = total_bytes as f64 / (1024.0 * 1024.0);
    let med_mib_s = mb / med_t;
    let med_mbps = (total_bytes as f64 * 8.0) / (med_t * 1_000_000.0);
    println!(
        "  {seg:2} conn | med={med_t:5.2}s (min={min_t:5.2}s, max={max_t:5.2}s) | {med_mib_s:6.2} MiB/s ({med_mbps:6.1} Mbps)"
    );
    (med_t, med_mib_s, med_mbps)
}

async fn bench_write_buffer(url: &str, seg: usize, buf_bytes: usize, out_dir: &PathBuf) -> f64 {
    let client = reqwest::Client::builder()
        .http1_only()
        .pool_max_idle_per_host(32)
        .tcp_nodelay(true)
        .build()
        .unwrap();

    let head = client.get(url).header("Range", "bytes=0-0").send().await.unwrap();
    let cr = head
        .headers()
        .get("content-range")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    drop(head);
    let total: u64 = cr.rsplit_once('/').unwrap().1.parse().unwrap();
    let segs = make_segments(total, seg);

    let part_path = out_dir.join(format!("buf-{buf_bytes}.part"));
    let _ = std::fs::remove_file(&part_path);
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&part_path)
        .unwrap();
    file.set_len(total).unwrap();
    let file = Arc::new(Mutex::new(file));

    let t0 = Instant::now();
    let mut handles = Vec::new();
    for s in segs {
        let client_c = client.clone();
        let url_c = url.to_string();
        let file_c = file.clone();
        handles.push(tokio::spawn(async move {
            let resp = client_c
                .get(&url_c)
                .header("Range", format!("bytes={}-{}", s.start, s.end))
                .send()
                .await
                .unwrap();
            let mut stream = resp.bytes_stream();
            let mut offset = s.start;
            let mut buf = Vec::with_capacity(buf_bytes);
            while let Some(Ok(chunk)) = stream.next().await {
                buf.extend_from_slice(&chunk);
                if buf.len() >= buf_bytes {
                    let mut fh: std::sync::MutexGuard<'_, File> = file_c.lock().unwrap();
                    fh.seek(SeekFrom::Start(offset)).unwrap();
                    fh.write_all(&buf).unwrap();
                    offset += buf.len() as u64;
                    buf.clear();
                }
            }
            if !buf.is_empty() {
                let mut fh = file_c.lock().unwrap();
                fh.seek(SeekFrom::Start(offset)).unwrap();
                fh.write_all(&buf).unwrap();
            }
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    drop(file);
    let dt = t0.elapsed().as_secs_f64();
    let _ = std::fs::remove_file(&part_path);
    let mib_s = (total as f64 / (1024.0 * 1024.0)) / dt;
    mib_s
}

#[tokio::main]
async fn main() {
    let out_dir = PathBuf::from(r"D:\WorkSpace\rustDownloadManager\target\bench_opt");
    let _ = std::fs::create_dir_all(&out_dir);

    println!("=== PART A: Real CDN (CacheFly 100 MiB, 3 runs each) ===");
    for seg in [1, 2, 4, 6, 8, 12, 16] {
        bench_url("https://cachefly.cachefly.net/100mb.test", seg, 3, &out_dir, "cf").await;
    }

    println!("\n=== PART B: Simulated Throttled Host (64 MiB, 4 MiB/s cap/conn, 40ms RTT) ===");
    let payload_64 = Arc::new(vec![0xABu8; 64 * 1024 * 1024]);
    let app_th = Router::new().route("/file", get(serve_throttled)).with_state(ThrottledState {
        data: payload_64.clone(),
        bytes_per_sec_per_conn: 4 * 1024 * 1024,
        first_byte_delay_ms: 40,
    });
    let listener_th = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr_th = listener_th.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener_th, app_th).await.unwrap() });
    let url_th = format!("http://{addr_th}/file");
    for seg in [1, 2, 4, 8, 12, 16] {
        bench_url(&url_th, seg, 1, &out_dir, "th").await;
    }

    println!("\n=== PART C: Pure Disk/Mutex Write Buffer Sweep (Local 256 MiB, 8 conn, 3 runs med) ===");
    let payload_256 = Arc::new(vec![0xCDu8; 256 * 1024 * 1024]);
    let app_fast = Router::new().route("/fast", get(serve_throttled)).with_state(ThrottledState {
        data: payload_256,
        bytes_per_sec_per_conn: 0,
        first_byte_delay_ms: 0,
    });
    let listener_f = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr_f = listener_f.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener_f, app_fast).await.unwrap() });
    let url_f = format!("http://{addr_f}/fast");
    for buf_kb in [16usize, 64, 256, 1024, 4096] {
        let mut speeds = Vec::new();
        for _ in 0..3 {
            speeds.push(bench_write_buffer(&url_f, 8, buf_kb * 1024, &out_dir).await);
        }
        let med = median(speeds);
        println!("  buffer={buf_kb:4} KiB | med={med:7.1} MiB/s");
    }

    let _ = std::fs::remove_dir_all(&out_dir);
}

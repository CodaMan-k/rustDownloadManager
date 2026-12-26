use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use mcdm_core::segmented::{run_segmented_download, SegmentedConfig};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let url = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "https://proof.ovh.net/files/100Mb.dat".to_string());
    let segs_arg: Vec<u8> = args
        .get(2)
        .map(|s| {
            s.split(',')
                .filter_map(|x| x.trim().parse::<u8>().ok())
                .collect()
        })
        .unwrap_or_else(|| vec![1, 4, 8, 16]);
    let out_dir = args
        .get(3)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("mcdm-bench"));
    let _ = std::fs::create_dir_all(&out_dir);

    println!("URL: {url}");
    println!("Out: {}", out_dir.display());
    println!("-------------------------------------------------------------");

    for seg in segs_arg {
        let part_path = out_dir.join(format!("bench-{seg}c.part"));
        let _ = std::fs::remove_file(&part_path);

        let start = Instant::now();
        let res = run_segmented_download(
            SegmentedConfig {
                url: url.clone(),
                headers: HashMap::new(),
                part_path: part_path.clone(),
                segment_count: seg,
                resume_segments: Vec::new(),
                resume_total: -1,
            },
            CancellationToken::new(),
            |p| println!("  [probe] total={} ranges={} final={}", p.total_bytes, p.supports_ranges, p.final_url),
            |_| {},
        )
        .await;
        let elapsed = start.elapsed().as_secs_f64();

        match res {
            Ok(()) => {
                let bytes = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
                let mb = bytes as f64 / (1024.0 * 1024.0);
                let mbps_bin = mb / elapsed;
                let mbps_net = (bytes as f64 * 8.0) / (elapsed * 1_000_000.0);
                let mut hash_str = String::new();
                if let Ok(data) = std::fs::read(&part_path) {
                    let h = Sha256::digest(&data);
                    hash_str = h[..6].iter().map(|b| format!("{b:02x}")).collect();
                }
                println!(
                    "MCDM ({seg:2} conn): {mb:6.2} MiB ({bytes} B) in {elapsed:6.2} s | {mbps_bin:6.2} MiB/s ({mbps_net:6.1} Mbps) | sha256={hash_str}..."
                );
                let _ = std::fs::remove_file(&part_path);
            }
            Err(e) => {
                println!("MCDM ({seg:2} conn): ERROR {e}");
            }
        }
    }
}

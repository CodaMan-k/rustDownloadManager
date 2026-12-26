# rustDownloadManager

Fast, lightweight Windows download manager written in **pure Rust** using **`iced 0.14`** (`tiny-skia` renderer), inspired by [mstcvk/mc-download-manager](https://github.com/mstcvk/mc-download-manager), with zero WebView2/Node runtime overhead.

## Highlights
- **Lightweight & Fast**: Single native process (~**39 MB** RAM idle vs ~239 MB FDM / ~411 MB Tauri+WebView2), **~13.2 MB** release binary.
- **Multi-Connection HTTP Range Engine** (`crates/mcdm-core/src/segmented.rs`):
  - Default optimal settings: **8 connections** per file (`1–16` configurable), **3 concurrent downloads**, **1 MiB write buffer**, `http1_only()` true parallel TCP streams, `15s` connect / `20s` idle timeouts.
  - Adaptive throttling on `429`/`503`, pause/resume with `.dm-<id>.part`, automatic single-stream fallback, cross-origin credential stripping on redirects, RFC 5987 `Content-Disposition`, and Windows filename sanitization.
- **Video Downloads via `yt-dlp` + `ffmpeg`** (`crates/mcdm-core/src/video.rs`):
  - Automatic JS runtime discovery (`deno` → `node` → `bun`) with `--remote-components ejs:github`.
  - Automatic cookieless retry for YouTube when cookies trigger `tv downgraded` / `"Only images are available"` / `"page needs to be reloaded"`.
  - Resolution/container/audio-only presets and 1-click `yt-dlp` update.
- **Browser Integration**:
  - Wire-compatible loopback HTTP bridge (`127.0.0.1:48213`) with strict `Origin`/`Host` validation and extension-only CORS/PNA headers.
  - Shared MV3 WebExtension (`extension/`) for Chrome, Edge, Brave, Opera, and Firefox (EN & TR).
  - Windows `HKCU` Native Messaging Host (`crates/mcdm-native-host` → `mcdm-native-host.exe`).
- **Desktop UX**: `iced::daemon` multi-window (main window + IDM-style progress window with segment bars & log), Windows system tray, clipboard watcher, `Ctrl+V` paste prompt, dark/light theme, category folders, EN/TR UI.

## Benchmarks (`CacheFly 100 MiB`, release build)
- Fast CDN (3-run median): `6 conn`: **81.1 MiB/s (680 Mbps)** · `8 conn`: **79.8 MiB/s (670 Mbps)** · `1 conn`: `76.2 MiB/s` · `16 conn`: `71.5 MiB/s`
- Per-connection throttled host (`64 MiB`, `40 ms` RTT): `1 conn`: `2.20 MiB/s` → `8 conn`: **16.53 MiB/s (7.5×)** → `16 conn`: **33.51 MiB/s (15.2×)**
- Write buffer sweep (`256 MiB` local, `8 conn`): `256 KiB`: `428.6 MiB/s` → **`1 MiB`: `497.4 MiB/s`**

## Workspace Layout
- `crates/mcdm-core` — Download engine, HTTP bridge, `yt-dlp` wrapper, settings, clipboard, Windows registry/browser helpers
- `crates/mcdm-native-host` — Stdio native messaging launcher (`mcdm-native-host.exe`)
- `crates/mcdm-gui` — Pure Rust `iced 0.14` desktop app (`rustDownloadManager.exe`)
- `extension` — Shared MV3 WebExtension (EN & TR)
- `assets/icons` — Shared app & tray icons

## Build & Test
```powershell
cargo test --workspace
cargo build --release --workspace
.\target\release\rustDownloadManager.exe
```

## License
MIT (see original project [mstcvk/mc-download-manager](https://github.com/mstcvk/mc-download-manager)).

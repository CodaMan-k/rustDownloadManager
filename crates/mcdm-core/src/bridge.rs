use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, options, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::models::{is_valid_http_url, BrowserCookie, DownloadKind, NewDownloadRequest};
use crate::settings::site_key;
use crate::store::DownloadStore;
use crate::video::locate_ytdlp;
use crate::windows_integration::{is_valid_chromium_id, note_extension_id};
use crate::{APP_VERSION, BRIDGE_APP_NAME, BUNDLED_EXTENSION_VERSION};

#[derive(Clone)]
struct BridgeState {
    store: Arc<DownloadStore>,
    port: u16,
}

pub struct BridgeHandle {
    pub port: u16,
    shutdown: Option<oneshot::Sender<()>>,
}

impl BridgeHandle {
    pub fn stop(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

pub fn origin_allowed(origin: Option<&str>) -> bool {
    let Some(origin) = origin else {
        return false;
    };
    if origin.is_empty() || origin == "null" {
        return false;
    }
    origin.starts_with("chrome-extension://")
        || origin.starts_with("safari-web-extension://")
        || origin.starts_with("moz-extension://")
}

fn extension_request(headers: &HeaderMap) -> bool {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if origin_allowed(origin) {
        return true;
    }
    let has_header = headers
        .get("x-mcdm-extension")
        .and_then(|v| v.to_str().ok())
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    origin.is_none() && has_header
}

fn host_allowed(headers: &HeaderMap, port: u16) -> bool {
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase())
    else {
        return false;
    };
    host == format!("127.0.0.1:{port}")
        || host == format!("localhost:{port}")
        || host == format!("[::1]:{port}")
}

fn browser_name(headers: &HeaderMap, query: Option<&str>) -> String {
    let mut browser = "other".to_string();
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        if origin.starts_with("safari-web-extension://") {
            browser = "safari".into();
        } else if origin.starts_with("chrome-extension://") {
            browser = "chrome".into();
        } else if origin.starts_with("moz-extension://") {
            browser = "firefox".into();
        }
    }
    if let Some(h) = headers
        .get("x-mcdm-extension")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase())
    {
        if ["safari", "chrome", "brave", "opera", "edge", "firefox"].contains(&h.as_str()) {
            browser = h;
        }
    }
    if let Some(q) = query {
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "browser" && !v.is_empty() {
                    browser = v.to_ascii_lowercase();
                }
            }
        }
    }
    browser
}

fn build_response(status: StatusCode, body: Value, origin: Option<&str>) -> Response {
    let mut resp = (status, Json(body)).into_response();
    let h = resp.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    if origin_allowed(origin) {
        if let Some(o) = origin.and_then(|s| HeaderValue::from_str(s).ok()) {
            h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
            h.insert(header::VARY, HeaderValue::from_static("Origin"));
            h.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static(
                    "Content-Type, X-MCDM-Extension, X-MCDM-Extension-Id, X-MCDM-Extension-Version",
                ),
            );
            h.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, OPTIONS"),
            );
            h.insert(
                header::HeaderName::from_static("access-control-allow-private-network"),
                HeaderValue::from_static("true"),
            );
            h.insert(
                header::HeaderName::from_static("access-control-allow-local-network"),
                HeaderValue::from_static("true"),
            );
        }
    }
    resp
}

fn validate_and_note(state: &BridgeState, headers: &HeaderMap, query: Option<&str>) -> Result<String, Response> {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if !extension_request(headers) || !host_allowed(headers, state.port) {
        return Err(build_response(
            StatusCode::FORBIDDEN,
            json!({ "ok": false, "error": "forbidden" }),
            origin,
        ));
    }
    let browser = browser_name(headers, query);
    let version = headers
        .get("x-mcdm-extension-version")
        .and_then(|v| v.to_str().ok());
    state.store.note_extension_connection(&browser, version);

    // Note Chromium extension ID so the native messaging host manifest stays authorized.
    let mut ext_id = headers
        .get("x-mcdm-extension-id")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    if let Some(o) = origin {
        if let Some(rest) = o.strip_prefix("chrome-extension://") {
            ext_id = Some(rest.split('/').next().unwrap_or("").to_string());
        }
    }
    if let Some(id) = ext_id {
        let id = id.to_ascii_lowercase();
        if is_valid_chromium_id(&id) {
            let data_dir = state.store.data_dir().to_path_buf();
            std::thread::spawn(move || note_extension_id(&data_dir, &id));
        }
    }

    Ok(browser)
}

async fn handle_options(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    _method: Method,
) -> Response {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if !extension_request(&headers) || !host_allowed(&headers, state.port) {
        return build_response(
            StatusCode::FORBIDDEN,
            json!({ "ok": false, "error": "forbidden" }),
            origin,
        );
    }
    build_response(StatusCode::OK, json!({ "ok": true }), origin)
}

async fn handle_ping(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if let Err(resp) = validate_and_note(&state, &headers, uri.query()) {
        return resp;
    }
    let settings = state.store.settings();
    let ytdlp = locate_ytdlp(&settings.ytdlp_path, state.store.data_dir()).is_some();
    let body = json!({
        "ok": true,
        "app": BRIDGE_APP_NAME,
        "version": APP_VERSION,
        "ytdlp": ytdlp,
        "active": state.store.active_count(),
        "captureExtensions": settings.capture_extensions(),
        "extensionVersion": BUNDLED_EXTENSION_VERSION,
        "browserOnlySites": settings.browser_only_sites,
        "bypassHosts": state.store.bypass_hosts(),
    });
    build_response(StatusCode::OK, body, origin)
}

async fn handle_downloads(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if let Err(resp) = validate_and_note(&state, &headers, uri.query()) {
        return resp;
    }
    let snap = state.store.snapshot();
    let items: Vec<Value> = snap
        .items
        .into_iter()
        .take(50)
        .map(|i| {
            json!({
                "id": i.id.to_string(),
                "name": i.file_name,
                "state": i.state.as_str(),
                "progress": i.progress,
                "speed": i.speed,
                "total": i.total_bytes,
                "received": i.received_bytes,
                "stage": i.stage,
            })
        })
        .collect();
    build_response(StatusCode::OK, json!({ "ok": true, "items": items }), origin)
}

async fn handle_download(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: axum::body::Bytes,
) -> Response {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    let browser = match validate_and_note(&state, &headers, uri.query()) {
        Ok(b) => b,
        Err(resp) => return resp,
    };

    let Ok(obj) = serde_json::from_slice::<Value>(&body) else {
        return build_response(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "invalid json" }),
            origin,
        );
    };
    let Some(url_str) = obj.get("url").and_then(|v| v.as_str()) else {
        return build_response(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "invalid url" }),
            origin,
        );
    };
    if !is_valid_http_url(url_str) {
        return build_response(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "invalid url" }),
            origin,
        );
    }

    let cookies: Option<Vec<BrowserCookie>> = obj
        .get("cookies")
        .and_then(|v| serde_json::from_value(v.clone()).ok());
    let extra_headers: HashMap<String, String> = obj
        .get("headers")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let kind = if obj.get("kind").and_then(|v| v.as_str()) == Some("video") {
        DownloadKind::Video
    } else {
        DownloadKind::File
    };
    let segments = obj
        .get("segments")
        .and_then(|v| v.as_u64())
        .map(|s| s.min(16) as u8);

    let req = NewDownloadRequest {
        url: url_str.to_string(),
        file_name: obj.get("filename").and_then(|v| v.as_str()).map(String::from),
        directory: None,
        referer: obj.get("referer").and_then(|v| v.as_str()).map(String::from),
        user_agent: obj.get("userAgent").and_then(|v| v.as_str()).map(String::from),
        cookie_header: obj.get("cookieHeader").and_then(|v| v.as_str()).map(String::from),
        cookies,
        extra_headers,
        kind,
        segments,
        source_browser: if browser == "other" { None } else { Some(browser) },
    };

    let item = state.store.add(req);
    build_response(
        StatusCode::OK,
        json!({ "ok": true, "id": item.id.to_string() }),
        origin,
    )
}

async fn handle_site(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: axum::body::Bytes,
) -> Response {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if let Err(resp) = validate_and_note(&state, &headers, uri.query()) {
        return resp;
    }
    let Ok(obj) = serde_json::from_slice::<Value>(&body) else {
        return build_response(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "invalid json" }),
            origin,
        );
    };
    let host = obj.get("host").and_then(|v| v.as_str()).unwrap_or("");
    let Some(on) = obj.get("browserOnly").and_then(|v| v.as_bool()) else {
        return build_response(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "host and browserOnly required" }),
            origin,
        );
    };
    if site_key(host).is_none() {
        return build_response(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "host and browserOnly required" }),
            origin,
        );
    }
    let sites = state.store.set_browser_only_site(host, on);
    build_response(
        StatusCode::OK,
        json!({ "ok": true, "browserOnlySites": sites }),
        origin,
    )
}

async fn handle_action(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: axum::body::Bytes,
) -> Response {
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    if let Err(resp) = validate_and_note(&state, &headers, uri.query()) {
        return resp;
    }
    let Ok(obj) = serde_json::from_slice::<Value>(&body) else {
        return build_response(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "invalid json" }),
            origin,
        );
    };
    let Some(id) = obj
        .get("id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
    else {
        return build_response(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "id and action required" }),
            origin,
        );
    };
    let Some(action) = obj.get("action").and_then(|v| v.as_str()) else {
        return build_response(
            StatusCode::BAD_REQUEST,
            json!({ "ok": false, "error": "id and action required" }),
            origin,
        );
    };

    match action {
        "pause" => state.store.pause(id),
        "resume" => state.store.resume(id),
        "cancel" => state.store.cancel(id),
        "remove" => state.store.remove(id, false),
        _ => {
            return build_response(
                StatusCode::BAD_REQUEST,
                json!({ "ok": false, "error": "unknown action" }),
                origin,
            );
        }
    }
    build_response(StatusCode::OK, json!({ "ok": true }), origin)
}

/// Start the loopback HTTP bridge on `127.0.0.1:<port>`.
/// Returns a handle containing the actual bound port (useful when passing port `0` in tests).
pub async fn start_server(store: Arc<DownloadStore>, port: u16) -> Result<BridgeHandle, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| {
        let msg = format!("Error: {e} (port {port} may be in use)");
        store.set_server_status(false, msg.clone());
        msg
    })?;
    let bound_port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let state = BridgeState {
        store: store.clone(),
        port: bound_port,
    };

    let router = Router::new()
        .route("/ping", get(handle_ping).options(handle_options))
        .route("/downloads", get(handle_downloads).options(handle_options))
        .route("/download", post(handle_download).options(handle_options))
        .route("/site", post(handle_site).options(handle_options))
        .route("/action", post(handle_action).options(handle_options))
        .fallback(options(handle_options))
        .with_state(state);

    let (tx, rx) = oneshot::channel::<()>();
    store.set_server_status(true, format!("Listening on 127.0.0.1:{bound_port}"));

    tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });

    Ok(BridgeHandle {
        port: bound_port,
        shutdown: Some(tx),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bridge_enforces_origin_security_and_handles_full_api() {
        let tmp = tempfile::tempdir().unwrap();
        let store = DownloadStore::new(tmp.path().to_path_buf());
        let handle = start_server(store.clone(), 0).await.unwrap();
        let port = handle.port;
        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{port}");

        // 1. Ordinary web page Origin must be rejected (403, no CORS header).
        let r = client
            .get(format!("{base}/ping"))
            .header("Origin", "https://evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
        assert!(r.headers().get("access-control-allow-origin").is_none());

        // 2. Opaque "null" origin must be rejected.
        let r = client
            .get(format!("{base}/ping"))
            .header("Origin", "null")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::FORBIDDEN);

        // 3. Valid extension origin succeeds and receives PNA + CORS headers.
        let ext_origin = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let r = client
            .get(format!("{base}/ping"))
            .header("Origin", ext_origin)
            .header("X-MCDM-Extension", "chrome")
            .header("X-MCDM-Extension-Version", "1.4.1")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(
            r.headers()
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some(ext_origin)
        );
        assert_eq!(
            r.headers()
                .get("access-control-allow-private-network")
                .and_then(|v| v.to_str().ok()),
            Some("true")
        );
        let ping: Value = r.json().await.unwrap();
        assert_eq!(ping["ok"], true);
        assert_eq!(ping["app"], "MCDownloadManager");

        // 4. POST /download -> GET /downloads -> POST /action -> POST /site round-trip.
        // Disable auto_start so the fake URL doesn't race a failed network request.
        let mut settings = store.settings();
        settings.auto_start = false;
        store.update_settings(settings);

        let r = client
            .post(format!("{base}/download"))
            .header("Origin", ext_origin)
            .json(&json!({
                "url": "https://example.com/archive.zip",
                "filename": "archive.zip",
                "kind": "file",
                "segments": 4
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let dl: Value = r.json().await.unwrap();
        let id = dl["id"].as_str().unwrap().to_string();

        let r = client
            .get(format!("{base}/downloads"))
            .header("X-MCDM-Extension", "chrome")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let list: Value = r.json().await.unwrap();
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
        assert_eq!(list["items"][0]["id"], id);

        let r = client
            .post(format!("{base}/action"))
            .header("Origin", ext_origin)
            .json(&json!({ "id": id, "action": "pause" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);

        let r = client
            .post(format!("{base}/site"))
            .header("Origin", ext_origin)
            .json(&json!({ "host": "https://www.wetransfer.com", "browserOnly": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let site: Value = r.json().await.unwrap();
        assert_eq!(site["browserOnlySites"], json!(["wetransfer.com"]));

        handle.stop();
    }
}

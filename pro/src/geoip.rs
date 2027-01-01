//! GeoIP support: GeoLite2-Country mmdb (auto-downloaded from GitHub via optional proxy,
//! or manually uploaded from the console). Country ISO code -> relay mapping lives in the
//! `geo_rules` setting and is independent from the CIDR `relay_rules` (CIDR wins).
use crate::util::{ApiError, ApiResult};
use axum::http::StatusCode;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, OnceLock};

pub const DEFAULT_GEOIP_URL: &str =
    "https://github.com/P3TERX/GeoLite.mmdb/raw/download/GeoLite2-Country.mmdb";

pub fn geoip_dir() -> std::path::PathBuf {
    crate::util::records_dir()
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("geoip")
}

pub fn db_path() -> std::path::PathBuf {
    geoip_dir().join("GeoLite2-Country.mmdb")
}

type Cached = (i64, Arc<maxminddb::Reader<Vec<u8>>>);

fn cache() -> &'static Mutex<Option<Cached>> {
    static C: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

fn load_reader() -> Option<Arc<maxminddb::Reader<Vec<u8>>>> {
    let path = db_path();
    let meta = std::fs::metadata(&path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if let Ok(guard) = cache().lock() {
        if let Some((m, r)) = guard.as_ref() {
            if *m == mtime {
                return Some(r.clone());
            }
        }
    }
    let bytes = std::fs::read(&path).ok()?;
    match maxminddb::Reader::from_source(bytes) {
        Ok(reader) => {
            let r = Arc::new(reader);
            if let Ok(mut g) = cache().lock() {
                *g = Some((mtime, r.clone()));
            }
            Some(r)
        }
        Err(e) => {
            log::warn!("geoip mmdb parse failed: {e}");
            None
        }
    }
}

/// Country ISO code (e.g. "CN") for the given IP.
pub fn lookup_country(ip: &IpAddr) -> Option<String> {
    let reader = load_reader()?;
    let country: maxminddb::geoip2::Country = reader.lookup(*ip).ok()?;
    country
        .country
        .and_then(|c| c.iso_code)
        .or_else(|| country.registered_country.and_then(|c| c.iso_code))
        .or_else(|| country.continent.and_then(|c| c.code))
        .map(|s| s.to_string())
}

pub fn status_json() -> Value {
    let p = db_path();
    match std::fs::metadata(&p) {
        Ok(m) => {
            let modified = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let build_epoch: Option<u64> = load_reader().map(|r| r.metadata.build_epoch);
            json!({
                "present": true,
                "size": m.len(),
                "modified_at": modified,
                "build_epoch": build_epoch,
                "path": "geoip/GeoLite2-Country.mmdb",
            })
        }
        Err(_) => json!({
            "present": false,
            "size": 0,
            "modified_at": 0,
            "build_epoch": Value::Null,
            "path": "geoip/GeoLite2-Country.mmdb",
        }),
    }
}

/// Validate the mmdb bytes and persist them atomically; returns (size, build_epoch).
pub fn save_bytes(bytes: &[u8]) -> ApiResult<(usize, u64)> {
    if bytes.len() < 1024 {
        return Err(ApiError::bad("file too small to be an mmdb database"));
    }
    let reader = maxminddb::Reader::from_source(bytes.to_vec())
        .map_err(|e| ApiError::bad(format!("not a valid mmdb database: {e}")))?;
    let build_epoch = reader.metadata.build_epoch;
    let dir = geoip_dir();
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::internal(format!("mkdir geoip: {e}")))?;
    let tmp = dir.join("GeoLite2-Country.mmdb.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| ApiError::internal(format!("write geoip tmp: {e}")))?;
    std::fs::rename(&tmp, db_path()).map_err(|e| ApiError::internal(format!("replace geoip db: {e}")))?;
    if let Ok(mut g) = cache().lock() {
        *g = None;
    }
    Ok((bytes.len(), build_epoch))
}

pub async fn effective_url(pool: &SqlitePool) -> String {
    let u = crate::model::setting(pool, "geoip_url").await.unwrap_or_default().trim().to_string();
    if u.is_empty() {
        DEFAULT_GEOIP_URL.to_string()
    } else {
        u
    }
}

/// Download the GeoIP database from GitHub (optionally through `geoip_proxy`) and install it.
pub async fn download(pool: &SqlitePool) -> ApiResult<Value> {
    let url = effective_url(pool).await;
    let proxy = crate::model::setting(pool, "geoip_proxy").await.unwrap_or_default().trim().to_string();
    let mut b = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .user_agent("rustdesk-pro-geoip-updater/1.0");
    if !proxy.is_empty() {
        let p = reqwest::Proxy::all(&proxy).map_err(|e| ApiError::bad(format!("invalid geoip proxy: {e}")))?;
        b = b.proxy(p);
    }
    let client = b.build().map_err(|e| ApiError::internal(format!("http client: {e}")))?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("geoip download failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            format!("geoip download failed: HTTP {}", resp.status()),
        ));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| ApiError::new(StatusCode::BAD_GATEWAY, format!("geoip download read failed: {e}")))?
        .to_vec();
    let (size, build_epoch) = match tokio::task::spawn_blocking(move || save_bytes(&bytes)).await {
        Ok(r) => r?,
        Err(e) => return Err(ApiError::internal(format!("geoip save task: {e}"))),
    };
    log::info!("geoip db updated: {} bytes, build_epoch={}, proxied={}", size, build_epoch, !proxy.is_empty());
    // Never echo the proxy address back (it may be a private host); only report whether one was used.
    Ok(json!({
        "ok": true,
        "size": size,
        "build_epoch": build_epoch,
        "url": url,
        "proxied": !proxy.is_empty(),
    }))
}

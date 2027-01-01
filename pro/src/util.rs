use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rand::RngCore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

static RECORDS_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn set_records_dir(p: std::path::PathBuf) {
    let _ = RECORDS_DIR.set(p);
}

pub fn records_dir() -> &'static std::path::PathBuf {
    RECORDS_DIR.get_or_init(|| std::path::PathBuf::from("data/records"))
}

static WEBUI_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn set_webui_dir(p: std::path::PathBuf) {
    let _ = WEBUI_DIR.set(p);
}

/// Directory holding the official WebUI static bundle (index.html, umi.*.js, chunks...).
pub fn webui_dir() -> &'static std::path::PathBuf {
    WEBUI_DIR.get_or_init(|| std::path::PathBuf::from("data/webui"))
}

pub fn rand_token(nbytes: usize) -> String {
    let mut b = vec![0u8; nbytes];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn new_guid() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Parse a JSON body leniently; empty/invalid bodies become `Value::Null`.
pub fn parse_body(body: &str) -> Value {
    if body.trim().is_empty() {
        return Value::Null;
    }
    serde_json::from_str(body).unwrap_or(Value::Null)
}

pub fn sv(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

pub fn si(v: &Value, key: &str) -> i64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

pub fn sb(v: &Value, key: &str) -> bool {
    match v.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => s == "true" || s == "1" || s == "Y",
        _ => false,
    }
}

pub fn query_opt<'a>(q: &'a std::collections::HashMap<String, String>, key: &str) -> Option<&'a str> {
    q.get(key).map(|s| s.as_str())
}

pub fn page_bounds(q: &std::collections::HashMap<String, String>) -> (i64, i64, i64) {
    let current = q
        .get("current")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|n| *n >= 1)
        .unwrap_or(1);
    let page_size = q
        .get("pageSize")
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|n| *n >= 1)
        .unwrap_or(100)
        .min(1000);
    (current, page_size, (current - 1) * page_size)
}

#[derive(Debug)]
pub struct ApiError {
    pub code: StatusCode,
    pub msg: String,
}

impl ApiError {
    pub fn new(code: StatusCode, msg: impl Into<String>) -> Self {
        Self { code, msg: msg.into() }
    }
    pub fn bad(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, msg)
    }
    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, msg)
    }
    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, msg)
    }
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, msg)
    }
    pub fn internal(msg: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, msg)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.msg)
    }
}
impl std::error::Error for ApiError {}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.code, Json(json!({ "error": self.msg }))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        log::error!("database error: {e}");
        ApiError::internal("internal server error")
    }
}
impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> Self {
        ApiError::bad(format!("bad json: {e}"))
    }
}
impl From<reqwest::Error> for ApiError {
    fn from(e: reqwest::Error) -> Self {
        log::error!("http request error: {e}");
        Self::new(StatusCode::BAD_GATEWAY, format!("upstream request failed: {e}"))
    }
}
impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        log::error!("internal error: {e:#}");
        ApiError::internal("internal server error")
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

/// HTTP 200 with a truly empty body (required by several client endpoints).
pub fn empty_ok() -> ApiResult<StatusCode> {
    Ok(StatusCode::OK)
}

/// Standard 32-byte secret key (base64) for API tokens etc.
pub fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' || c == '(' || c == ')' { c } else { '_' })
        .collect()
}

/// Constant-time byte comparison (used for shared secrets).
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

// ---- in-process failure rate limiter (per key: window start + failure count) ----

fn rate_map() -> &'static std::sync::Mutex<std::collections::HashMap<String, (i64, u32)>> {
    static M: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, (i64, u32)>>> =
        std::sync::OnceLock::new();
    M.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// True while fewer than `max` failures were recorded for `key` within `window_secs`.
pub fn rate_allowed(key: &str, max: u32, window_secs: i64) -> bool {
    let t = now();
    let Ok(mut map) = rate_map().lock() else { return true };
    if map.len() > 10_000 {
        map.retain(|_, (start, _)| t - *start < window_secs);
    }
    match map.get(key) {
        Some((start, count)) => t - *start >= window_secs || *count < max,
        None => true,
    }
}

pub fn rate_fail(key: &str, window_secs: i64) {
    let t = now();
    if let Ok(mut map) = rate_map().lock() {
        let e = map.entry(key.to_string()).or_insert((t, 0));
        if t - e.0 >= window_secs {
            *e = (t, 1);
        } else {
            e.1 = e.1.saturating_add(1);
        }
    }
}

pub fn rate_clear(key: &str) {
    if let Ok(mut map) = rate_map().lock() {
        map.remove(key);
    }
}

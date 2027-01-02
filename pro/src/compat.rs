//! Compatibility layer for the OFFICIAL RustDesk Server Pro web console ("/api/*" wire format).
//! Lets the official UmiJS WebUI (served from data/webui via /static/*) talk to our backend.
//! Our numeric ids are exposed as string "guid"s.
use crate::auth::{auth_user, hash_password, require_scope};
use crate::model::{device_by_id, set_setting, setting, setting_bool, user_by_id, user_by_name, Device, User};
use crate::util::{new_guid, now, parse_body, rand_token, sha256_hex, sv, ApiError};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Map, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn jerr(msg: &str) -> Json<Value> {
    Json(json!({ "error": msg }))
}

async fn op(pool: &SqlitePool, headers: &HeaderMap) -> Result<User, Response> {
    let user = op_boot(pool, headers).await?;
    if let Some(r) = must_change_pw(&user) {
        return Err(r);
    }
    Ok(user)
}

/// Like `op()` but ignores the must-change-password gate (used by initialState so the
/// first-login dialog can boot inside the console).
async fn op_boot(pool: &SqlitePool, headers: &HeaderMap) -> Result<User, Response> {
    let user = auth_user(pool, headers).await.map_err(|e| e.into_response())?;
    if !user.is_admin && crate::auth::console_scopes(pool, &user).await.is_empty() {
        return Err(ApiError::forbidden("Admin required!").into_response());
    }
    Ok(user)
}

/// While the account still uses the default password every console endpoint is blocked
/// with this error; the injected first-login dialog changes it via /api/account/*.
fn must_change_pw(user: &User) -> Option<Response> {
    if user.must_change_password {
        Some(
            (StatusCode::FORBIDDEN, Json(json!({ "error": "Please change the default password first." })))
                .into_response(),
        )
    } else {
        None
    }
}

/// Like `op()` but requires a specific console scope (same scope names as `/admin/api/*`).
async fn op_scope(pool: &SqlitePool, headers: &HeaderMap, scope: &str) -> Result<User, Response> {
    let user = require_scope(pool, headers, scope).await.map_err(|e| e.into_response())?;
    if let Some(r) = must_change_pw(&user) {
        return Err(r);
    }
    Ok(user)
}

/// Audit endpoints: `audits` scope + the ONLY_ADMIN_ACCESS_LOGS gate (mirrors /api/audit*).
async fn op_audits(pool: &SqlitePool, headers: &HeaderMap) -> Result<User, Response> {
    let user = op_scope(pool, headers, "audits").await?;
    if !user.is_admin && setting_bool(pool, "only_admin_access_logs", false).await {
        return Err(ApiError::forbidden("Access denied").into_response());
    }
    Ok(user)
}

fn id_of(v: &Value, key: &str) -> Option<i64> {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_i64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

fn list_of(v: &Value, keys: &[&str]) -> Vec<String> {
    for k in keys {
        if let Some(Value::Array(a)) = v.get(*k) {
            return a
                .iter()
                .filter_map(|x| match x {
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })
                .collect();
        }
    }
    if let Value::Array(a) = v {
        return a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect();
    }
    Vec::new()
}

fn like(pat: &str) -> String {
    let trimmed = pat.trim();
    if trimmed.starts_with('%') && trimmed.ends_with('%') && trimmed.len() >= 2 {
        trimmed.to_string()
    } else {
        format!("%{}%", trimmed)
    }
}

fn truthy(v: &str) -> bool {
    matches!(v.trim().to_ascii_uppercase().as_str(), "TRUE" | "Y" | "YES" | "1" | "ON")
}

pub fn webui_present() -> bool {
    crate::util::webui_dir().join("index.html").is_file()
}

// ---------------------------------------------------------------------------
// static hosting of the official WebUI (data/webui -> /static/*)
// ---------------------------------------------------------------------------

/// The official console's "new version available" check looks up
/// `rustdesk/rustdesk-server-pro/releases/latest` on GitHub from the admin's browser.
/// While serving the official JS bundle we swap that repo slug for our own repository
/// (`PRO_UPDATE_REPO`, default `fovepig/rustdesk-suite`), so the update hint (and its
/// link) points at our releases. The files in data/webui stay untouched on disk.
const OFFICIAL_UPDATE_SLUG: &[u8] = b"rustdesk/rustdesk-server-pro/releases/latest";

fn update_repo() -> String {
    std::env::var("PRO_UPDATE_REPO")
        .ok()
        .map(|s| s.trim().trim_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "fovepig/rustdesk-suite".to_string())
}

/// Replace every occurrence of `from` with `to` (fast no-op when absent).
fn replace_bytes(bytes: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    if from.is_empty() || bytes.len() < from.len() || !bytes.windows(from.len()).any(|w| w == from) {
        return bytes;
    }
    let mut out = Vec::with_capacity(bytes.len() + to.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// Footer "rustdesk.com" link item in the official console bundle — dropped entirely.
const FOOTER_RUSTDESK_ITEM: &[u8] =
    br#",{key:"RustDesk",title:"rustdesk.com",href:"https://rustdesk.com",blankTarget:!0}"#;

/// Footer credit that replaces every upstream attribution in the served WebUI bundle.
const OUR_CREDIT: &[u8] = "ZCloud. Ltd. 参与二次开发".as_bytes();
/// Upstream company name still present in the English fallback string and the bundled
/// web client (the locale entries are rewritten wholesale by `rewrite_copyright_values`).
const UPSTREAM_CREDIT: &[u8] = b"Purslane Tech Pte. Ltd.";
const UPSTREAM_CREDIT_FALLBACK: &[u8] = b"Purslane Tech Pte. Ltd. Produced";

/// Rewrite every `app.copyright.produced":"<value>"` locale entry (whatever the
/// language, including \u-escaped values) to the same credit sentence.
fn rewrite_copyright_values(bytes: Vec<u8>, credit: &[u8]) -> Vec<u8> {
    const KEY: &[u8] = br#"app.copyright.produced":""#;
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let Some(pos) = bytes[i..].windows(KEY.len()).position(|w| w == KEY) else {
            out.extend_from_slice(&bytes[i..]);
            break;
        };
        let start = i + pos + KEY.len();
        let Some(end) = bytes[start..].iter().position(|&b| b == b'"') else {
            out.extend_from_slice(&bytes[i..]);
            break;
        };
        out.extend_from_slice(&bytes[i..start]);
        out.extend_from_slice(credit);
        i = start + end;
    }
    out
}

/// Serve-time rewrites for the official UI bundle (`data/webui` on disk stays untouched):
/// 1. "new version available" check -> our repo's releases
/// 2. hard-coded rustdesk.com references removed / redirected to our repo
/// 3. footer credit -> "ZCloud. Ltd. 参与二次开发" in every locale / fallback / web client
/// 4. catch-all: no `rustdesk.com` string may leak from the served bundle
fn rewrite_ui_bundle(mut bytes: Vec<u8>) -> Vec<u8> {
    let repo = update_repo();
    bytes = replace_bytes(bytes, OFFICIAL_UPDATE_SLUG, format!("{repo}/releases/latest").as_bytes());
    bytes = replace_bytes(bytes, FOOTER_RUSTDESK_ITEM, b"");
    let releases = format!("https://github.com/{repo}/releases");
    bytes = replace_bytes(
        bytes,
        b"https://rustdesk.com/docs/en/self-host/rustdesk-server-pro/license/#renewupgrade-license",
        releases.as_bytes(),
    );
    bytes = replace_bytes(bytes, b"https://rustdesk.com/build/tasks/", releases.as_bytes());
    bytes = replace_bytes(
        bytes,
        b"https://rustdesk.com/docs/en/self-host/client-configuration/advanced-settings/",
        format!("https://github.com/{repo}").as_bytes(),
    );
    bytes = rewrite_copyright_values(bytes, OUR_CREDIT);
    bytes = replace_bytes(bytes, UPSTREAM_CREDIT_FALLBACK, OUR_CREDIT);
    bytes = replace_bytes(bytes, UPSTREAM_CREDIT, OUR_CREDIT);
    replace_bytes(bytes, b"rustdesk.com", format!("github.com/{repo}").as_bytes())
}

/// A relative path made only of normal components (no `..`, no root, no Windows
/// drive/UNC prefix such as `C:` that `Path::join` would treat as absolute).
fn safe_rel_path(p: &str) -> bool {
    if p.is_empty() || p.contains('\\') || p.contains(':') || p.contains("..") {
        return false;
    }
    std::path::Path::new(p)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
}

pub async fn static_asset(Path(path): Path<String>) -> Response {
    if !safe_rel_path(&path) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let full = crate::util::webui_dir().join(&path);
    let mut bytes = match tokio::fs::read(&full).await {
        Ok(b) => b,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let ext = full.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if matches!(ext.as_str(), "js" | "mjs") {
        bytes = rewrite_ui_bundle(bytes);
    } else if ext == "html" && path == "index.html" {
        // First-login dialog for the default account: inject our helper script.
        if let Ok(text) = std::str::from_utf8(&bytes) {
            if !text.contains("/assets/pwchange.js") {
                bytes = text
                    .replace("</body>", "<script src=\"/assets/pwchange.js\"></script></body>")
                    .into_bytes();
            }
        }
    }
    let ct = match ext.as_str() {
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        "json" | "map" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    ([(header::CONTENT_TYPE, ct)], bytes).into_response()
}

// ---------------------------------------------------------------------------
// bootstrap / auth / settings
// ---------------------------------------------------------------------------

const OFFICIAL_KEYS: [&str; 19] = [
    "ONLY_ADMIN_ACCESS_LOGS",
    "IDP_ALLOW_LOCAL_PASSWORD_LOGIN",
    "ID_CHANGE_SUPPORT",
    "ALWAYS_USE_RELAY",
    "RELAY_SERVERS",
    "LICENSE",
    "DISABLE_NEW_DEVICE",
    "DISABLE_TCP_HTTP_PROXY",
    "ENABLE_SWITCH_SIDES_BYPASS_ACL",
    "DEPLOYMENT_REQUIRED",
    "ACCESS_REQUIRE_LOGIN",
    "ONLY_ADMIN_ACCESS_UNASSIGNED",
    "ALLOW_NON_ADMIN_SEE_OTHER_GROUP",
    "AUDIT_RETENTION_DAYS",
    "DISABLE_READ_ACCESSIBLE",
    "NEW_USER_ENFORCE_TFA",
    "SYNC_DEVICE_NAME_WITH_HOSTNAME",
    "TFA_ISSUER",
    "SESSION_EXPIRE_SINCE_LOGIN",
];

/// official key -> our internal setting key
async fn our_value_for_key(pool: &SqlitePool, key: &str) -> String {
    let raw = setting(pool, &format!("off:{key}")).await.unwrap_or_default();
    if !raw.is_empty() {
        return raw;
    }
    let s = crate::model::setting(pool, key).await.unwrap_or_default();
    match key {
        "IDP_ALLOW_LOCAL_PASSWORD_LOGIN" => "TRUE".to_string(),
        "ONLY_ADMIN_ACCESS_LOGS" => if setting_bool(pool, "only_admin_access_logs", false).await { "TRUE".into() } else { String::new() },
        "DISABLE_NEW_DEVICE" => if setting_bool(pool, "disable_new_device", false).await { "TRUE".into() } else { String::new() },
        "DEPLOYMENT_REQUIRED" => if setting_bool(pool, "deployment_required", false).await { "TRUE".into() } else { String::new() },
        "ACCESS_REQUIRE_LOGIN" => if setting_bool(pool, "access_require_login", false).await { "TRUE".into() } else { String::new() },
        "ONLY_ADMIN_ACCESS_UNASSIGNED" => if setting_bool(pool, "only_admin_access_unassigned", false).await { "TRUE".into() } else { String::new() },
        "ALLOW_NON_ADMIN_SEE_OTHER_GROUP" => if setting_bool(pool, "allow_non_admin_see_other_group", false).await { "TRUE".into() } else { String::new() },
        "DISABLE_READ_ACCESSIBLE" => if setting_bool(pool, "disable_read_accessible", false).await { "TRUE".into() } else { String::new() },
        "NEW_USER_ENFORCE_TFA" => if setting_bool(pool, "new_user_enforce_tfa", false).await { "TRUE".into() } else { String::new() },
        "ID_CHANGE_SUPPORT" => if setting_bool(pool, "id_change_support", true).await { "TRUE".into() } else { String::new() },
        "AUDIT_RETENTION_DAYS" => s,
        "TFA_ISSUER" => setting(pool, "site_name").await.unwrap_or_default(),
        "SESSION_EXPIRE_SINCE_LOGIN" => {
            let h: i64 = setting(pool, "session_expire_hours").await.unwrap_or_default().trim().parse().unwrap_or(0);
            if h > 0 { (h * 3600).to_string() } else { String::new() }
        }
        "RELAY_SERVERS" => setting(pool, "relay_servers_list").await.unwrap_or_default(),
        "ALWAYS_USE_RELAY" => setting(pool, "always_use_relay").await.unwrap_or_default(),
        "LICENSE" | "DISABLE_TCP_HTTP_PROXY" | "ENABLE_SWITCH_SIDES_BYPASS_ACL" | "SYNC_DEVICE_NAME_WITH_HOSTNAME" => s,
        _ => s,
    }
}

async fn apply_official_setting(pool: &SqlitePool, key: &str, value: &str) {
    // Always keep the raw official value for the initialState echo.
    if OFFICIAL_KEYS.contains(&key) {
        let _ = set_setting(pool, &format!("off:{key}"), value).await;
    }
    let on = if truthy(value) { "1" } else { "0" };
    match key {
        "ONLY_ADMIN_ACCESS_LOGS" => { let _ = set_setting(pool, "only_admin_access_logs", on).await; }
        "DISABLE_NEW_DEVICE" => { let _ = set_setting(pool, "disable_new_device", on).await; }
        "DEPLOYMENT_REQUIRED" => { let _ = set_setting(pool, "deployment_required", on).await; }
        "ACCESS_REQUIRE_LOGIN" => { let _ = set_setting(pool, "access_require_login", on).await; }
        "ONLY_ADMIN_ACCESS_UNASSIGNED" => { let _ = set_setting(pool, "only_admin_access_unassigned", on).await; }
        "ALLOW_NON_ADMIN_SEE_OTHER_GROUP" => { let _ = set_setting(pool, "allow_non_admin_see_other_group", on).await; }
        "DISABLE_READ_ACCESSIBLE" => { let _ = set_setting(pool, "disable_read_accessible", on).await; }
        "NEW_USER_ENFORCE_TFA" => { let _ = set_setting(pool, "new_user_enforce_tfa", on).await; }
        "ID_CHANGE_SUPPORT" => { let _ = set_setting(pool, "id_change_support", on).await; }
        "AUDIT_RETENTION_DAYS" => { let _ = set_setting(pool, "audit_retention_days", value.trim()).await; }
        "TFA_ISSUER" => { let _ = set_setting(pool, "site_name", value.trim()).await; }
        "SESSION_EXPIRE_SINCE_LOGIN" => {
            let secs: i64 = value.trim().parse().unwrap_or(0);
            let hours = if secs > 0 { (secs / 3600).max(1) } else { 0 };
            let _ = set_setting(pool, "session_expire_hours", &hours.to_string()).await;
        }
        "RELAY_SERVERS" => { let _ = set_setting(pool, "relay_servers_list", value.trim()).await; }
        "ALWAYS_USE_RELAY" => { let _ = set_setting(pool, "always_use_relay", value.trim()).await; }
        _ => {}
    }
}

/// The official console bundle we host comes from RustDesk Server Pro 1.8.8 — report the
/// same version so the UI looks identical to an official deployment (no "new version
/// available" hint, no version fingerprint).
const OFFICIAL_CONSOLE_VERSION: &str = "1.8.8";

/// Default licence key accepted by this compat layer (override with env `PRO_LICENSE`).
/// Checked in the backend only — never hard-coded in the web frontend.
const DEFAULT_LICENSE_KEY: &str = "Rustdesk@dzy-lic!";

fn expected_license_key() -> String {
    std::env::var("PRO_LICENSE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_LICENSE_KEY.to_string())
}

/// POST /api/initialState
pub async fn initial_state(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    let user = match op_boot(&pool, &headers).await {
        Ok(u) => u,
        Err(r) => return r,
    };
    let mut settings = Vec::new();
    for k in OFFICIAL_KEYS {
        settings.push(json!({ "key": k, "value": our_value_for_key(&pool, k).await }));
    }
    let mut user_v = user.payload();
    user_v["info"] = json!({ "email_alarm_notification": true });
    user_v["admin_roles"] = json!([]);
    user_v["status_tfa"] = json!(if user.tfa_enabled { 2 } else { 0 });
    let team = setting(&pool, "team_name").await.unwrap_or_default();
    let team_email = setting(&pool, "team_contact").await.unwrap_or_default();
    let mut out = json!({
        "version": OFFICIAL_CONSOLE_VERSION,
        "user": user_v,
        "team": {
            "name": if team.is_empty() { "Default".to_string() } else { team },
            "email": if team_email.is_empty() { "Default".to_string() } else { team_email },
        },
        "group": { "guid": "1", "name": "Default", "team": "1", "created_at": now() },
        "settings": settings,
    });
    if user.is_admin {
        // License is validated here on the backend: empty -> official "License is not set"
        // dialog; wrong key -> "Your license is invalid."; matching key -> active "Basic".
        let lic = setting(&pool, "off:LICENSE").await.unwrap_or_default();
        if lic.trim().is_empty() {
            out["license"] = json!({ "status_text": "License is not set" });
        } else if lic.trim() == expected_license_key() {
            out["license"] = json!({
                "type": "Basic",
                "max_users": 100,
                "max_peers": 1000,
                "expiry": now() + 365 * 86400,
            });
        } else {
            out["license"] = json!({ "status_text": "Your license is invalid." });
        }
    }
    Json(out).into_response()
}

/// GET /api/cfg
pub async fn cfg(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op(&pool, &headers).await {
        return r;
    }
    Json(json!({
        "key": setting(&pool, "hbbs_public_key").await.unwrap_or_default(),
        "port": setting(&pool, "hbbs_port").await.unwrap_or_else(|_| "21116".into()),
    }))
    .into_response()
}

/// GET /api/user/info
pub async fn user_info(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op(&pool, &headers).await {
        return r;
    }
    Json(json!({ "email_alarm_notification": true })).into_response()
}

/// GET /api/used_count
pub async fn used_count(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op(&pool, &headers).await {
        return r;
    }
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&pool).await.unwrap_or(0);
    let peers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices").fetch_one(&pool).await.unwrap_or(0);
    Json(json!({ "users": users, "peers": peers })).into_response()
}

/// GET /api/names?table=&pattern=&type=&purpose=&limit=&offset=
pub async fn names(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = op(&pool, &headers).await {
        return r;
    }
    let Some(table) = q.get("table").cloned() else {
        return (StatusCode::BAD_REQUEST, "missing field `table`").into_response();
    };
    let pat = like(q.get("pattern").cloned().unwrap_or_default().as_str());
    let limit: i64 = q.get("limit").and_then(|x| x.parse().ok()).unwrap_or(10).clamp(1, 1000);
    let offset: i64 = q.get("offset").and_then(|x| x.parse().ok()).unwrap_or(0).max(0);
    let typ: i64 = q.get("type").and_then(|x| x.parse().ok()).unwrap_or(0);
    let rows: Vec<String> = match table.as_str() {
        "user" => sqlx::query_scalar("SELECT name FROM users WHERE name LIKE ? ORDER BY name LIMIT ? OFFSET ?")
            .bind(&pat).bind(limit).bind(offset).fetch_all(&pool).await.unwrap_or_default(),
        "grp" => {
            let sql = if typ == 1 {
                "SELECT name FROM device_groups WHERE name LIKE ? ORDER BY name LIMIT ? OFFSET ?"
            } else {
                "SELECT name FROM user_groups WHERE name LIKE ? ORDER BY name LIMIT ? OFFSET ?"
            };
            sqlx::query_scalar(sql).bind(&pat).bind(limit).bind(offset).fetch_all(&pool).await.unwrap_or_default()
        }
        "strategy" => sqlx::query_scalar("SELECT name FROM strategies WHERE name LIKE ? ORDER BY name LIMIT ? OFFSET ?")
            .bind(&pat).bind(limit).bind(offset).fetch_all(&pool).await.unwrap_or_default(),
        "roles" => sqlx::query_scalar("SELECT name FROM roles WHERE kind = 'admin' AND name LIKE ? ORDER BY name LIMIT ? OFFSET ?")
            .bind(&pat).bind(limit).bind(offset).fetch_all(&pool).await.unwrap_or_default(),
        "control_role" => sqlx::query_scalar("SELECT name FROM roles WHERE kind = 'control' AND name LIKE ? ORDER BY name LIMIT ? OFFSET ?")
            .bind(&pat).bind(limit).bind(offset).fetch_all(&pool).await.unwrap_or_default(),
        "custom_client" => sqlx::query_scalar("SELECT name FROM custom_clients WHERE name LIKE ? ORDER BY name LIMIT ? OFFSET ?")
            .bind(&pat).bind(limit).bind(offset).fetch_all(&pool).await.unwrap_or_default(),
        _ => return jerr("invalid table name").into_response(),
    };
    Json(json!(rows)).into_response()
}

/// GET /api/session/exp_time
pub async fn session_exp_get(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op(&pool, &headers).await {
        return r;
    }
    let h: i64 = setting(&pool, "session_expire_hours").await.unwrap_or_default().trim().parse().unwrap_or(0);
    let secs = if h > 0 { h * 3600 } else { 30 * 86400 };
    Json(json!(secs)).into_response()
}

/// PUT /api/session/exp_time
pub async fn session_exp_put(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await {
        return r;
    }
    let v = parse_body(&body);
    let secs = match &v {
        Value::Number(n) => n.as_i64().unwrap_or(0),
        Value::String(s) => s.trim().parse().unwrap_or(0),
        _ => 0,
    };
    let hours = if secs > 0 { (secs / 3600).max(1) } else { 0 };
    let _ = set_setting(&pool, "session_expire_hours", &hours.to_string()).await;
    Json(json!({})).into_response()
}

/// GET /api/id-change-support
pub async fn id_change_get(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op(&pool, &headers).await {
        return r;
    }
    Json(json!(setting_bool(&pool, "id_change_support", true).await)).into_response()
}

/// PUT /api/id-change-support  (body: JSON boolean string)
pub async fn id_change_put(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await {
        return r;
    }
    let v = parse_body(&body);
    let on = match &v {
        Value::Bool(b) => *b,
        Value::String(s) => truthy(s),
        _ => false,
    };
    let _ = set_setting(&pool, "id_change_support", if on { "1" } else { "0" }).await;
    Json(json!({})).into_response()
}

/// GET /api/check/read?file=
pub async fn check_read(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op(&pool, &headers).await {
        return r;
    }
    StatusCode::OK.into_response()
}

/// GET /api/notices (official 404)
pub async fn notices() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
}

// ---------------------------------------------------------------------------
// first-login credential change (default admin account: admin / test1234)
// ---------------------------------------------------------------------------

/// GET /api/account/password-state — polled by the injected first-login dialog.
pub async fn account_password_state(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    let user = match auth_user(&pool, &headers).await {
        Ok(u) => u,
        Err(e) => return e.into_response(),
    };
    Json(json!({ "must_change": user.must_change_password, "username": user.name })).into_response()
}

/// POST /api/account/change-credentials {password, confirm_password?, username?} —
/// required on first login with the default account; the username change is optional.
pub async fn account_change_credentials(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    let user = match auth_user(&pool, &headers).await {
        Ok(u) => u,
        Err(e) => return e.into_response(),
    };
    let v = parse_body(&body);
    let password = sv(&v, "password");
    let confirm = sv(&v, "confirm_password");
    // Outside the forced first-login flow the current password must be supplied
    // (rate limited: 10 wrong attempts per 10 minutes per account).
    if !user.must_change_password {
        let rl_key = format!("pwchange:{}", user.id);
        if !crate::util::rate_allowed(&rl_key, 10, 600) {
            return (StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({ "error": "Too many failed attempts, please try again later" })))
                .into_response();
        }
        let cur = sv(&v, "current_password");
        if cur.is_empty() || !crate::auth::verify_password(&cur, &user.password_hash).await {
            crate::util::rate_fail(&rl_key, 600);
            return jerr("Current password is incorrect").into_response();
        }
        crate::util::rate_clear(&rl_key);
    }
    if password.len() < 8 {
        return jerr("Password must be at least 8 characters").into_response();
    }
    if password == "test1234" {
        return jerr("The new password must not be the default password").into_response();
    }
    if !confirm.is_empty() && confirm != password {
        return jerr("Passwords do not match").into_response();
    }
    let new_name = sv(&v, "username").trim().to_string();
    let new_name = if new_name.is_empty() || new_name == user.name {
        user.name.clone()
    } else {
        if new_name.len() > 64 || new_name.contains(' ') {
            return jerr("Invalid user name").into_response();
        }
        if let Some(other) = user_by_name(&pool, &new_name).await.ok().flatten() {
            if other.id != user.id {
                return jerr("User already exists").into_response();
            }
        }
        new_name
    };
    let hash = match hash_password(&password).await {
        Ok(h) => h,
        Err(e) => return e.into_response(),
    };
    let res = sqlx::query("UPDATE users SET name = ?, password_hash = ?, must_change_password = 0, updated_at = ? WHERE id = ?")
        .bind(&new_name)
        .bind(&hash)
        .bind(now())
        .bind(user.id)
        .execute(&pool)
        .await;
    if let Err(e) = res {
        log::error!("account_change_credentials: {e}");
        return jerr("Failed to update credentials").into_response();
    }
    // Revoke every other session of this account (keep the caller's own token).
    let keep = presented_hash(&headers);
    let _ = sqlx::query("DELETE FROM auth_tokens WHERE user_id = ? AND token_hash != ?")
        .bind(user.id)
        .bind(&keep)
        .execute(&pool)
        .await;
    crate::admin::audit_admin(&pool, &user, "user.update", json!({"id": user.id, "self": true, "username_changed": new_name != user.name})).await;
    Json(json!({ "ok": true, "username": new_name })).into_response()
}

// ---------------------------------------------------------------------------
// audits (plural console endpoints)
// ---------------------------------------------------------------------------

/// Official console-audit (typ 0..5, iop 1..38) codes for our console action names.
fn console_audit_typ_iop(action: &str) -> (i64, i64) {
    match action {
        "group.create" | "user_group.create" => (0, 1),
        "group.update" => (0, 10),
        "group.delete" | "user_group.delete" => (0, 4),
        "user.create" | "invite.create" => (1, 2),
        "user.update" => (1, 11),
        "user.delete" => (1, 13),
        "user.tfa_backup_codes" => (1, 23),
        "user.session_delete" | "user.logout_all" => (1, 27),
        "device.update" => (2, 12),
        "device.delete" => (2, 14),
        "custom_client.create" => (2, 1),
        "custom_client.update" => (2, 10),
        "custom_client.delete" => (2, 4),
        "ab_profile.create" | "ab_profile.update" | "ab_bin.restore" => (3, 15),
        "ab_profile.delete" | "ab_bin.clear" => (3, 16),
        "role.create" => (4, 29),
        "role.update" => (4, 31),
        "role.delete" => (4, 30),
        _ => (0, 10),
    }
}

async fn device_name_map(pool: &SqlitePool) -> HashMap<String, String> {
    sqlx::query("SELECT id, hostname FROM devices")
        .fetch_all(pool)
        .await
        .unwrap_or_default()
        .iter()
        .map(|r| (r.get::<String, _>("id"), r.get::<String, _>("hostname")))
        .collect()
}

/// Official console audit pages expect: created_at as unix **seconds** (they do
/// `new Date(created_at * 1000)`), `info` as a JSON **string**, numeric enum fields
/// (conn_type / typ / iop), one row per connection session (new + close merged).
async fn audits_page(
    pool: &SqlitePool,
    kind: &str,
    q: &HashMap<String, String>,
) -> Json<Value> {
    let current: i64 = q.get("current").and_then(|x| x.parse().ok()).filter(|n| *n >= 1).unwrap_or(1);
    let page_size: i64 = q.get("pageSize").and_then(|x| x.parse().ok()).filter(|n| *n >= 1).unwrap_or(10).min(1000);
    let rows = sqlx::query("SELECT * FROM audits WHERE kind = ? ORDER BY id ASC")
        .bind(kind)
        .fetch_all(pool)
        .await
        .unwrap_or_default();
    let names = device_name_map(pool).await;
    let name_of = |id: &str| names.get(id).cloned().unwrap_or_default();
    let mut items: Vec<Value> = Vec::new();
    if kind == "conn" {
        // Our ingest stores one "new" row (enriched in place by the "auth" event) plus a
        // separate "close" row sharing the guid — build one official item per session.
        let mut idx: HashMap<String, usize> = HashMap::new();
        for r in rows.iter() {
            let guid: String = r.get("guid");
            let ts: i64 = r.get("ts");
            let action: String = r.get("action");
            let note: String = r.get("note");
            let data_str: String = r.get("data");
            let data: Value = serde_json::from_str(&data_str).unwrap_or(Value::Null);
            if action == "close" {
                if let Some(&i) = idx.get(&guid) {
                    items[i]["end_time"] = json!(ts);
                }
                continue;
            }
            if let Some(&i) = idx.get(&guid) {
                // later events for the same session: only fill in what is still missing
                let it = &mut items[i];
                if it["remote"].as_str().unwrap_or("").is_empty() {
                    let dev: String = r.get("device_id");
                    it["remote"] = json!(dev);
                    it["remote_device_name"] = json!(name_of(&dev));
                }
                if it["local"].as_str().unwrap_or("").is_empty() {
                    let peer: String = r.get("peer_id");
                    if !peer.is_empty() {
                        it["local"] = json!(peer);
                    }
                }
                continue;
            }
            let device_id: String = r.get("device_id");
            let peer_id: String = r.get("peer_id");
            let typ: i64 = r.get("typ");
            let primary_auth = data.get("primary_auth").and_then(|x| x.as_i64()).unwrap_or(0);
            let two_factor = data.get("two_factor").and_then(|x| x.as_i64()).unwrap_or(0);
            let mut info = data.clone();
            if let Some(o) = info.as_object_mut() {
                if !o.contains_key("ip") {
                    let ip: String = r.get("ip");
                    if !ip.is_empty() {
                        o.insert("ip".into(), json!(ip));
                    }
                }
            }
            idx.insert(guid.clone(), items.len());
            items.push(json!({
                "guid": guid,
                "conn_type": typ,
                "type": typ,
                "remote": device_id,
                "remote_device_name": name_of(&device_id),
                "local": peer_id,
                "controller_user": "",
                "created_at": ts,
                "end_time": Value::Null,
                "primary_auth": primary_auth,
                "two_factor": two_factor,
                "note": note,
                "info": info.to_string(),
            }));
        }
    } else {
        for r in rows.iter() {
            let guid: String = r.get("guid");
            let ts: i64 = r.get("ts");
            let typ: i64 = r.get("typ");
            let device_id: String = r.get("device_id");
            let peer_id: String = r.get("peer_id");
            let note: String = r.get("note");
            let data_str: String = r.get("data");
            let data: Value = serde_json::from_str(&data_str).unwrap_or(Value::Null);
            let item = match kind {
                "console" => {
                    let action: String = r.get("action");
                    let (ctyp, iop) = console_audit_typ_iop(&action);
                    let operator = data.get("admin").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let detail = data.get("detail").cloned().unwrap_or_else(|| json!({}));
                    json!({
                        "guid": guid,
                        "typ": ctyp,
                        "operator": operator,
                        "iop": iop,
                        "created_at": ts,
                        "info": detail.to_string(),
                        "action": action,
                        "note": note,
                    })
                }
                "file" => {
                    let path = data.get("path").and_then(|x| x.as_str()).unwrap_or("").to_string();
                    json!({
                        "guid": guid,
                        "created_at": ts,
                        "type": typ,
                        "typ": typ,
                        "remote": device_id,
                        "remote_device_name": name_of(&device_id),
                        "local": peer_id,
                        "controller_user": "",
                        "path": path,
                        "info": data_str,
                    })
                }
                _ => {
                    // alarm
                    let info = match data.get("info") {
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => other.to_string(),
                        None => data_str,
                    };
                    json!({
                        "guid": guid,
                        "created_at": ts,
                        "typ": typ,
                        "device": device_id,
                        "report_device_name": name_of(&device_id),
                        "account": "",
                        "info": info,
                    })
                }
            };
            items.push(item);
        }
    }
    // newest first, then in-memory pagination
    items.reverse();
    let total = items.len() as i64;
    let offset = ((current - 1) * page_size).max(0) as usize;
    let page: Vec<Value> = items.into_iter().skip(offset).take(page_size as usize).collect();
    Json(json!({ "data": page, "total": total }))
}

pub async fn audits_conn(State(pool): State<SqlitePool>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(r) = op_audits(&pool, &headers).await { return r; }
    audits_page(&pool, "conn", &q).await.into_response()
}
pub async fn audits_file(State(pool): State<SqlitePool>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(r) = op_audits(&pool, &headers).await { return r; }
    audits_page(&pool, "file", &q).await.into_response()
}
pub async fn audits_alarm(State(pool): State<SqlitePool>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(r) = op_audits(&pool, &headers).await { return r; }
    audits_page(&pool, "alarm", &q).await.into_response()
}
pub async fn audits_console(State(pool): State<SqlitePool>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(r) = op_audits(&pool, &headers).await { return r; }
    audits_page(&pool, "console", &q).await.into_response()
}

/// POST /api/audit/disconnect {audit_guid}
pub async fn audit_disconnect(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_audits(&pool, &headers).await { return r; }
    let v = parse_body(&body);
    let guid = sv(&v, "audit_guid");
    let row = sqlx::query_as::<_, (String, i64)>("SELECT device_id, ended FROM audits WHERE guid = ?")
        .bind(&guid)
        .fetch_optional(&pool)
        .await
        .ok()
        .flatten();
    if let Some((device_id, _)) = row {
        if let Some(dev) = device_by_id(&pool, &device_id).await.ok().flatten() {
            let conns: Vec<i64> = serde_json::from_str(&dev.online_conns).unwrap_or_default();
            let _ = sqlx::query("UPDATE devices SET disconnect_conns = ? WHERE id = ?")
                .bind(serde_json::to_string(&conns).unwrap_or_else(|_| "[]".into()))
                .bind(&device_id)
                .execute(&pool)
                .await;
        }
    }
    Json(json!({})).into_response()
}

// ---------------------------------------------------------------------------
// user list / CRUD
// ---------------------------------------------------------------------------

async fn role_name(pool: &SqlitePool, id: Option<i64>, kind: &str) -> String {
    let Some(id) = id else { return String::new() };
    sqlx::query_scalar::<_, String>("SELECT name FROM roles WHERE id = ? AND kind = ?")
        .bind(id)
        .bind(kind)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

async fn strategy_name(pool: &SqlitePool, id: Option<i64>) -> String {
    let Some(id) = id else { return String::new() };
    sqlx::query_scalar::<_, String>("SELECT name FROM strategies WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

async fn user_group_names(pool: &SqlitePool, user_id: i64) -> Vec<String> {
    sqlx::query_scalar::<_, String>(
        "SELECT g.name FROM user_group_members m JOIN user_groups g ON g.id = m.group_id WHERE m.user_id = ? ORDER BY g.id",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

/// GET /api/user-list
pub async fn user_list(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "users").await { return r; }
    let current: i64 = q.get("current").and_then(|x| x.parse().ok()).filter(|n| *n >= 1).unwrap_or(1);
    let page_size: i64 = q.get("pageSize").and_then(|x| x.parse().ok()).filter(|n| *n >= 1).unwrap_or(10).min(1000);
    let rows = sqlx::query("SELECT * FROM users ORDER BY id").fetch_all(&pool).await.unwrap_or_default();
    let mut all = Vec::new();
    for r in rows {
        let u = match User::from_row(&r) { Ok(u) => u, Err(_) => continue };
        let groups = user_group_names(&pool, u.id).await;
        let admin_role_name = role_name(&pool, u.admin_role_id, "admin").await;
        let admin_roles: Vec<String> = if admin_role_name.is_empty() { Vec::new() } else { vec![admin_role_name.clone()] };
        let item = json!({
            "guid": u.id.to_string(),
            "name": u.name,
            "display_name": u.display_name,
            "email": u.email,
            "note": u.note,
            "status": u.status,
            "is_admin": u.is_admin,
            "group_name": groups.first().cloned().unwrap_or_default(),
            "group_names": groups,
            "strategy": u.strategy_id.map(|x| x.to_string()).unwrap_or_default(),
            "strategy_name": strategy_name(&pool, u.strategy_id).await,
            "admin_role_name": admin_role_name,
            "admin_roles": admin_roles,
            "control_role_name": role_name(&pool, u.control_role_id, "control").await,
            "third_auth_type": if u.third_auth_type.is_empty() { Value::Null } else { json!(u.third_auth_type) },
        });
        all.push(item);
    }
    // fuzzy filters
    let want = |k: &str, item: &Value| -> Option<String> {
        q.get(k).map(|v| v.trim().trim_matches('%').to_ascii_lowercase()).filter(|v| !v.is_empty() && v != "-").and_then(|needle| {
            let field = item.get(k).and_then(|x| x.as_str()).unwrap_or("").to_ascii_lowercase();
            if field.contains(&needle) { Some(needle) } else { None }
        })
    };
    let filtered: Vec<Value> = all
        .into_iter()
        .filter(|it| {
            ["name", "email", "note", "display_name", "group_name", "strategy_name", "admin_role_name", "control_role_name"]
                .iter()
                .all(|k| q.get(*k).map(|v| v.trim().trim_matches('%').is_empty()).unwrap_or(true) || want(k, it).is_some())
        })
        .collect();
    let total = filtered.len();
    let page: Vec<Value> = filtered.into_iter().skip(((current - 1) * page_size).max(0) as usize).take(page_size as usize).collect();
    Json(json!({ "data": page, "total": total })).into_response()
}

async fn set_user_group(pool: &SqlitePool, user_id: i64, group_name: &str) {
    let _ = sqlx::query("DELETE FROM user_group_members WHERE user_id = ?").bind(user_id).execute(pool).await;
    let name = group_name.trim();
    if name.is_empty() {
        return;
    }
    let gid: Option<i64> = sqlx::query_scalar("SELECT id FROM user_groups WHERE name = ?")
        .bind(name)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
    let gid = match gid {
        Some(g) => g,
        None => match sqlx::query("INSERT INTO user_groups (name, created_at) VALUES (?, ?)")
            .bind(name)
            .bind(now())
            .execute(pool)
            .await
        {
            Ok(r) => r.last_insert_rowid(),
            Err(_) => return,
        },
    };
    let _ = sqlx::query("INSERT OR IGNORE INTO user_group_members (group_id, user_id) VALUES (?, ?)")
        .bind(gid)
        .bind(user_id)
        .execute(pool)
        .await;
}

async fn find_strategy(pool: &SqlitePool, name: &str) -> Option<i64> {
    if name.trim().is_empty() {
        return None;
    }
    sqlx::query_scalar("SELECT id FROM strategies WHERE name = ?")
        .bind(name.trim())
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
}

/// The official user form sends `admin_roles` (array of role names) while other
/// callers use `admin_role_name` (single name) — accept both.
fn admin_role_name_of(v: &Value) -> String {
    let n = sv(v, "admin_role_name");
    if !n.trim().is_empty() {
        return n;
    }
    if let Some(Value::Array(a)) = v.get("admin_roles") {
        if let Some(s) = a.first().and_then(|x| x.as_str()) {
            return s.to_string();
        }
    }
    String::new()
}

/// POST /api/user  (create)
pub async fn user_create(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    let me = match op_scope(&pool, &headers, "users").await { Ok(u) => u, Err(r) => return r };
    let v = parse_body(&body);
    // The "users" scope is coarse: only a primary administrator may hand out administrator
    // status or console roles (otherwise any users-scope operator could escalate).
    if !me.is_admin
        && (crate::util::sb(&v, "is_admin")
            || !admin_role_name_of(&v).trim().is_empty()
            || !sv(&v, "control_role_name").trim().is_empty())
    {
        return (StatusCode::FORBIDDEN,
                Json(json!({ "error": "Only the primary administrator can assign administrator status or roles" })))
            .into_response();
    }
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() || name.len() > 64 || name.contains(' ') {
        return jerr("Invalid user name").into_response();
    }
    if user_by_name(&pool, &name).await.ok().flatten().is_some() {
        return jerr("User already exists").into_response();
    }
    let password = {
        let p = sv(&v, "password");
        if p.is_empty() { rand_token(6) } else { p }
    };
    let hash = match hash_password(&password).await {
        Ok(h) => h,
        Err(e) => return e.into_response(),
    };
    let t = now();
    let strategy = find_strategy(&pool, &sv(&v, "strategy_name")).await;
    let admin_role = sqlx::query_scalar::<_, i64>("SELECT id FROM roles WHERE kind = 'admin' AND name = ?")
        .bind(admin_role_name_of(&v).trim()).fetch_optional(&pool).await.ok().flatten();
    let control_role = sqlx::query_scalar::<_, i64>("SELECT id FROM roles WHERE kind = 'control' AND name = ?")
        .bind(sv(&v, "control_role_name").trim()).fetch_optional(&pool).await.ok().flatten();
    let res = sqlx::query(
        "INSERT INTO users (name, display_name, email, password_hash, note, status, is_admin, strategy_id, admin_role_id, control_role_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(if sv(&v, "display_name").is_empty() { name.clone() } else { sv(&v, "display_name") })
    .bind(sv(&v, "email"))
    .bind(&hash)
    .bind(sv(&v, "note"))
    .bind(if v.get("status").is_some() { crate::util::si(&v, "status") } else { 1 })
    .bind(if crate::util::sb(&v, "is_admin") { 1i64 } else { 0i64 })
    .bind(strategy)
    .bind(admin_role)
    .bind(control_role)
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await;
    match res {
        Ok(r) => {
            let uid = r.last_insert_rowid();
            let gname = {
                let g = sv(&v, "group_name");
                if g.is_empty() { sv(&v, "grp") } else { g }
            };
            set_user_group(&pool, uid, &gname).await;
            Json(json!({ "guid": uid.to_string() })).into_response()
        }
        Err(e) => {
            log::error!("compat user_create: {e}");
            jerr("Failed to create user").into_response()
        }
    }
}

/// PUT /api/user  (update; body includes guid + changed fields)
pub async fn user_update(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    let me = match op_scope(&pool, &headers, "users").await { Ok(u) => u, Err(r) => return r };
    let v = parse_body(&body);
    let Some(id) = id_of(&v, "guid") else { return jerr("missing guid").into_response() };
    let Some(mut user) = user_by_id(&pool, id).await.ok().flatten() else { return jerr("User not found").into_response() };
    if !me.is_admin {
        if user.is_admin {
            return (StatusCode::FORBIDDEN,
                    Json(json!({ "error": "Only the primary administrator can modify an administrator account" })))
                .into_response();
        }
        if v.get("is_admin").is_some()
            || v.get("admin_role_name").is_some()
            || v.get("admin_roles").is_some()
            || v.get("control_role_name").is_some()
        {
            return (StatusCode::FORBIDDEN,
                    Json(json!({ "error": "Only the primary administrator can change administrator status or roles" })))
                .into_response();
        }
    }
    let t = now();
    for (key, col) in [("display_name", "display_name"), ("email", "email"), ("note", "note"), ("avatar", "avatar")] {
        if let Some(val) = v.get(key).and_then(|x| x.as_str()) {
            let _ = sqlx::query(&format!("UPDATE users SET {col} = ?, updated_at = ? WHERE id = ?"))
                .bind(val)
                .bind(t)
                .bind(id)
                .execute(&pool)
                .await;
        }
    }
    if let Some(pw) = v.get("password").and_then(|x| x.as_str()) {
        if !pw.is_empty() {
            if let Ok(h) = hash_password(pw).await {
                let _ = sqlx::query("UPDATE users SET password_hash = ?, must_change_password = 0, updated_at = ? WHERE id = ?")
                    .bind(&h).bind(t).bind(id).execute(&pool).await;
            }
        }
    }
    if v.get("status").is_some() {
        let st = crate::util::si(&v, "status");
        if st == 0 && id == me.id {
            return jerr("Cannot disable yourself").into_response();
        }
        let _ = sqlx::query("UPDATE users SET status = ?, updated_at = ? WHERE id = ?")
            .bind(st).bind(t).bind(id).execute(&pool).await;
    }
    if v.get("is_admin").is_some() {
        let make_admin = crate::util::sb(&v, "is_admin");
        if !make_admin && user.is_admin {
            let admins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE is_admin = 1").fetch_one(&pool).await.unwrap_or(0);
            if admins <= 1 {
                return jerr("Cannot demote the last admin").into_response();
            }
        }
        let _ = sqlx::query("UPDATE users SET is_admin = ?, updated_at = ? WHERE id = ?")
            .bind(if make_admin { 1i64 } else { 0i64 }).bind(t).bind(id).execute(&pool).await;
    }
    if let Some(name) = v.get("strategy_name").and_then(|x| x.as_str()) {
        let sid = find_strategy(&pool, name).await;
        let _ = sqlx::query("UPDATE users SET strategy_id = ?, updated_at = ? WHERE id = ?")
            .bind(sid).bind(t).bind(id).execute(&pool).await;
        user.strategy_id = sid;
    }
    if let Some(name) = v.get("group_name").or_else(|| v.get("grp")).and_then(|x| x.as_str()) {
        set_user_group(&pool, id, name).await;
    }
    for (key, kind, col) in [("admin_role_name", "admin", "admin_role_id"), ("control_role_name", "control", "control_role_id")] {
        if let Some(name) = v.get(key).and_then(|x| x.as_str()) {
            let rid: Option<i64> = if name.trim().is_empty() {
                None
            } else {
                sqlx::query_scalar("SELECT id FROM roles WHERE kind = ? AND name = ?")
                    .bind(kind).bind(name.trim()).fetch_optional(&pool).await.ok().flatten()
            };
            let _ = sqlx::query(&format!("UPDATE users SET {col} = ?, updated_at = ? WHERE id = ?"))
                .bind(rid).bind(t).bind(id).execute(&pool).await;
        }
    }
    // The official edit form sends the whole `admin_roles` name array (only when
    // changed); our model keeps a single admin role, so use the first name.
    if v.get("admin_role_name").is_none() {
        if let Some(arr) = v.get("admin_roles") {
            if arr.is_array() {
                let name = arr.as_array().and_then(|a| a.first()).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                let rid: Option<i64> = if name.is_empty() {
                    None
                } else {
                    sqlx::query_scalar("SELECT id FROM roles WHERE kind = 'admin' AND name = ?")
                        .bind(&name).fetch_optional(&pool).await.ok().flatten()
                };
                let _ = sqlx::query("UPDATE users SET admin_role_id = ?, updated_at = ? WHERE id = ?")
                    .bind(rid).bind(t).bind(id).execute(&pool).await;
            }
        }
    }
    Json(json!({})).into_response()
}

/// DELETE /api/user/{id}
pub async fn user_delete(State(pool): State<SqlitePool>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    let me = match op_scope(&pool, &headers, "users").await { Ok(u) => u, Err(r) => return r };
    let Some(uid) = id.trim().parse::<i64>().ok() else { return jerr("User not found").into_response() };
    if uid == me.id {
        return jerr("Cannot delete yourself").into_response();
    }
    if let Some(target) = user_by_id(&pool, uid).await.ok().flatten() {
        if target.is_admin {
            if !me.is_admin {
                return (StatusCode::FORBIDDEN,
                        Json(json!({ "error": "Only the primary administrator can delete an administrator account" })))
                    .into_response();
            }
            let admins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE is_admin = 1").fetch_one(&pool).await.unwrap_or(0);
            if admins <= 1 {
                return jerr("Cannot delete the last admin").into_response();
            }
        }
    }
    let _ = sqlx::query("DELETE FROM users WHERE id = ?").bind(uid).execute(&pool).await;
    let _ = sqlx::query("DELETE FROM auth_tokens WHERE user_id = ?").bind(uid).execute(&pool).await;
    let _ = sqlx::query("UPDATE devices SET user_id = NULL WHERE user_id = ?").bind(uid).execute(&pool).await;
    let _ = sqlx::query("DELETE FROM user_group_members WHERE user_id = ?").bind(uid).execute(&pool).await;
    Json(json!({})).into_response()
}

/// PUT /api/enable-users {rows:[guid...], disable:bool}
pub async fn enable_users(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    let me = match op_scope(&pool, &headers, "users").await { Ok(u) => u, Err(r) => return r };
    let v = parse_body(&body);
    let disable = crate::util::sb(&v, "disable");
    let status = if disable { 0i64 } else { 1i64 };
    for g in list_of(&v, &["rows", "guids", "users", "ids"]) {
        if let Ok(uid) = g.trim().parse::<i64>() {
            if disable && uid == me.id {
                continue;
            }
            if !me.is_admin {
                if let Some(t) = user_by_id(&pool, uid).await.ok().flatten() {
                    if t.is_admin {
                        continue;
                    }
                }
            }
            let _ = sqlx::query("UPDATE users SET status = ?, updated_at = ? WHERE id = ?")
                .bind(status).bind(now()).bind(uid).execute(&pool).await;
        }
    }
    Json(json!({})).into_response()
}

/// PUT /api/user/note {rows:[guid...], note}
pub async fn users_note(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "users").await { return r; }
    let v = parse_body(&body);
    let note = sv(&v, "note");
    for g in list_of(&v, &["rows", "guids", "users", "ids"]) {
        if let Ok(uid) = g.trim().parse::<i64>() {
            let _ = sqlx::query("UPDATE users SET note = ?, updated_at = ? WHERE id = ?")
                .bind(&note).bind(now()).bind(uid).execute(&pool).await;
        }
    }
    Json(json!({})).into_response()
}

// ---------------------------------------------------------------------------
// sessions / tokens
// ---------------------------------------------------------------------------

fn presented_hash(headers: &HeaderMap) -> String {
    crate::auth::bearer(headers).map(|t| sha256_hex(t.as_bytes())).unwrap_or_default()
}

/// GET /api/user/sessions (own sessions)
pub async fn user_sessions(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    let user = match op(&pool, &headers).await { Ok(u) => u, Err(r) => return r };
    let cur = presented_hash(&headers);
    let t = now();
    let rows = sqlx::query("SELECT token_hash, device_id, created_at, expires_at FROM auth_tokens WHERE user_id = ? ORDER BY created_at DESC")
        .bind(user.id)
        .fetch_all(&pool)
        .await
        .unwrap_or_default();
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            let hash: String = r.get("token_hash");
            let created: i64 = r.get("created_at");
            let expires: i64 = r.get("expires_at");
            json!({
                "id": hash,
                "ip": "",
                "device_info": {},
                "token": { "name": "", "perms": {} },
                "created_at": created,
                "expiry_at": expires,
                "ttl_secs": (expires - t).max(0),
                "current": hash == cur,
            })
        })
        .collect();
    Json(json!(data)).into_response()
}

/// PUT /api/user/delete-session {id}
pub async fn user_delete_session(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    let user = match op(&pool, &headers).await { Ok(u) => u, Err(r) => return r };
    let v = parse_body(&body);
    let id = sv(&v, "id");
    if !id.is_empty() {
        let _ = sqlx::query("DELETE FROM auth_tokens WHERE user_id = ? AND token_hash = ?")
            .bind(user.id).bind(&id).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

/// POST /api/user/force-logout {guid? | rows?: [guids]}
pub async fn user_force_logout(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "users").await { return r; }
    let v = parse_body(&body);
    let mut ids: Vec<i64> = list_of(&v, &["rows", "guids", "users"]).into_iter().filter_map(|s| s.parse().ok()).collect();
    if let Some(g) = id_of(&v, "guid") {
        ids.push(g);
    }
    for uid in ids {
        let _ = sqlx::query("DELETE FROM auth_tokens WHERE user_id = ?").bind(uid).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

/// GET /api/tokens
pub async fn tokens_list(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "tokens").await { return r; }
    let rows = sqlx::query("SELECT id, name, created_at, last_used_at FROM api_tokens ORDER BY id DESC")
        .fetch_all(&pool)
        .await
        .unwrap_or_default();
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            let id: i64 = r.get("id");
            let name: String = r.get("name");
            json!({
                "id": id.to_string(),
                "name": name,
                "ip": "",
                "device_info": {},
                "token": { "name": name, "perms": {} },
                "created_at": r.get::<i64, _>("created_at"),
                "expiry_at": 0,
                "ttl_secs": -1,
                "current": false,
            })
        })
        .collect();
    Json(json!(data)).into_response()
}

/// POST /api/tokens
pub async fn tokens_create(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "tokens").await { return r; }
    let v = parse_body(&body);
    let name = {
        let n = sv(&v, "name");
        if n.is_empty() { "token".to_string() } else { n }
    };
    let token = format!("rdpro_{}", rand_token(24));
    let hash = sha256_hex(token.as_bytes());
    let _ = sqlx::query("INSERT INTO api_tokens (token_hash, name, created_at) VALUES (?, ?, ?)")
        .bind(&hash).bind(&name).bind(now()).execute(&pool).await;
    Json(json!({ "token": token })).into_response()
}

/// DELETE /api/tokens/{id}
pub async fn tokens_delete(State(pool): State<SqlitePool>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "tokens").await { return r; }
    if let Ok(rid) = id.trim().parse::<i64>() {
        let _ = sqlx::query("DELETE FROM api_tokens WHERE id = ?").bind(rid).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

// ---------------------------------------------------------------------------
// groups — official GroupType: 0 = user groups, 1 = device groups.
// User-group guids are offset by USER_GROUP_GUID_BASE so numeric ids of the two
// tables never collide inside /api/delete-groups arrays (official uses UUIDs).
// ---------------------------------------------------------------------------

const USER_GROUP_GUID_BASE: i64 = 1_000_000_000;

fn ug_guid(id: i64) -> String {
    (USER_GROUP_GUID_BASE + id).to_string()
}

/// user-group id from a guid string
fn ug_id(guid: &str) -> Option<i64> {
    let n = guid.trim().parse::<i64>().ok()?;
    if n > USER_GROUP_GUID_BASE { Some(n - USER_GROUP_GUID_BASE) } else { None }
}

/// device-group id from a guid string
fn dg_id(guid: &str) -> Option<i64> {
    let n = guid.trim().parse::<i64>().ok()?;
    if n > 0 && n < USER_GROUP_GUID_BASE { Some(n) } else { None }
}

async fn group_rows(pool: &SqlitePool, typ: i64) -> Vec<Value> {
    if typ == 1 {
        // device groups
        let rows = sqlx::query(
            "SELECT g.id, g.name, g.note, g.created_at, COALESCE(g.strategy_id, 0) AS strategy_id, \
             COALESCE((SELECT name FROM strategies s WHERE s.id = g.strategy_id), '') AS strategy_name, \
             (SELECT COUNT(*) FROM devices d WHERE d.device_group_id = g.id) AS device_count \
             FROM device_groups g ORDER BY g.id",
        )
        .fetch_all(pool)
        .await
        .unwrap_or_default();
        rows.iter()
            .map(|r| {
                let sid: i64 = r.get::<i64, _>("strategy_id");
                json!({
                    "guid": r.get::<i64, _>("id").to_string(),
                    "name": r.get::<String, _>("name"),
                    "note": r.get::<String, _>("note"),
                    "created_at": r.get::<i64, _>("created_at"),
                    "team": "1",
                    "strategy": if sid > 0 { sid.to_string() } else { String::new() },
                    "strategy_name": r.get::<String, _>("strategy_name"),
                    "access_to": [],
                    "accessed_from": [],
                    "c_name": format!("device_group_{}", r.get::<i64, _>("id")),
                    "device_count": r.get::<i64, _>("device_count"),
                })
            })
            .collect::<Vec<Value>>()
    } else {
        // user groups
        let rows = sqlx::query("SELECT id, name, note, created_at FROM user_groups ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap_or_default();
        rows.iter()
            .map(|r| {
                json!({
                    "guid": ug_guid(r.get::<i64, _>("id")),
                    "name": r.get::<String, _>("name"),
                    "note": r.get::<String, _>("note"),
                    "created_at": r.get::<i64, _>("created_at"),
                    "team": "1",
                    "strategy": "",
                    "access_to": [],
                    "accessed_from": [],
                    "c_name": format!("user_group_{}", r.get::<i64, _>("id")),
                    "device_count": 0,
                })
            })
            .collect::<Vec<Value>>()
    }
}

/// GET /api/groups?type=0|1
pub async fn groups_list(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "groups").await { return r; }
    let Some(typ) = q.get("type").and_then(|x| x.parse::<i64>().ok()) else {
        return jerr("Invalid group type: None").into_response();
    };
    if typ != 0 && typ != 1 {
        return jerr(&format!("Invalid group type: Some(\"{typ}\")")).into_response();
    }
    let current: i64 = q.get("current").and_then(|x| x.parse().ok()).filter(|n| *n >= 1).unwrap_or(1);
    let page_size: i64 = q.get("pageSize").and_then(|x| x.parse().ok()).filter(|n| *n >= 1).unwrap_or(10).min(1000);
    let mut all = group_rows(&pool, typ).await;
    let name_f = q.get("name").map(|s| s.trim().trim_matches('%').to_ascii_lowercase()).unwrap_or_default();
    let note_f = q.get("note").map(|s| s.trim().trim_matches('%').to_ascii_lowercase()).unwrap_or_default();
    if !name_f.is_empty() && name_f != "-" {
        all.retain(|x| x["name"].as_str().unwrap_or("").to_ascii_lowercase().contains(&name_f));
    }
    if !note_f.is_empty() && note_f != "-" {
        all.retain(|x| x["note"].as_str().unwrap_or("").to_ascii_lowercase().contains(&note_f));
    }
    let total = all.len();
    let page: Vec<Value> = all.into_iter().skip(((current - 1) * page_size).max(0) as usize).take(page_size as usize).collect();
    Json(json!({ "data": page, "total": total })).into_response()
}

fn group_type_of(v: &Value, q: &HashMap<String, String>) -> i64 {
    v.get("type").and_then(|x| x.as_i64()).or_else(|| q.get("type").and_then(|x| x.parse().ok())).unwrap_or(0)
}

/// POST /api/group  {name, note?, type?}  (type 0 = user group, 1 = device group)
pub async fn group_create(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "groups").await { return r; }
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() {
        return jerr("Group name is empty").into_response();
    }
    let typ = group_type_of(&v, &HashMap::new());
    let dup: Option<i64> = if typ == 1 {
        sqlx::query_scalar("SELECT 1 FROM device_groups WHERE name = ?").bind(&name).fetch_optional(&pool).await.ok().flatten()
    } else {
        sqlx::query_scalar("SELECT 1 FROM user_groups WHERE name = ?").bind(&name).fetch_optional(&pool).await.ok().flatten()
    };
    if dup.is_some() {
        return jerr("Group already exists").into_response();
    }
    let res = if typ == 1 {
        sqlx::query("INSERT INTO device_groups (name, note, created_at) VALUES (?, ?, ?)")
            .bind(&name).bind(sv(&v, "note")).bind(now()).execute(&pool).await
    } else {
        sqlx::query("INSERT INTO user_groups (name, note, created_at) VALUES (?, ?, ?)")
            .bind(&name).bind(sv(&v, "note")).bind(now()).execute(&pool).await
    };
    match res {
        Ok(r) => {
            let new_id = r.last_insert_rowid();
            let guid = if typ == 1 { new_id.to_string() } else { ug_guid(new_id) };
            Json(json!({ "guid": guid })).into_response()
        }
        Err(e) => {
            log::error!("compat group_create: {e}");
            jerr("Failed to create group").into_response()
        }
    }
}

/// PUT /api/group  {guid, name, note?, strategy_name?, type?}
pub async fn group_update(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "groups").await { return r; }
    let v = parse_body(&body);
    let Some(guid_s) = v.get("guid").and_then(|x| match x {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }) else {
        return jerr("missing guid").into_response();
    };
    let typ = group_type_of(&v, &HashMap::new());
    let (table, id) = if typ == 1 {
        match dg_id(&guid_s) {
            Some(id) => ("device_groups", id),
            None => return jerr("Cannot find this group.").into_response(),
        }
    } else {
        match ug_id(&guid_s) {
            Some(id) => ("user_groups", id),
            None => return jerr("Cannot find this group.").into_response(),
        }
    };
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
        let _ = sqlx::query(&format!("UPDATE {table} SET name = ? WHERE id = ?")).bind(name.trim()).bind(id).execute(&pool).await;
    }
    if let Some(note) = v.get("note").and_then(|x| x.as_str()) {
        let _ = sqlx::query(&format!("UPDATE {table} SET note = ? WHERE id = ?")).bind(note).bind(id).execute(&pool).await;
    }
    if typ == 1 {
        if let Some(s) = v.get("strategy_name").and_then(|x| x.as_str()) {
            let sid = find_strategy(&pool, s).await;
            let _ = sqlx::query("UPDATE device_groups SET strategy_id = ? WHERE id = ?").bind(sid).bind(id).execute(&pool).await;
        }
    }
    Json(json!({})).into_response()
}

/// PUT /api/delete-groups  body: [guid...]
pub async fn delete_groups(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "groups").await { return r; }
    let v = parse_body(&body);
    let gtype: Option<i64> = v.get("type").and_then(|x| x.as_i64());
    for g in list_of(&v, &["rows", "guids", "keys"]) {
        let Ok(n) = g.trim().parse::<i64>() else { continue };
        // Guid ranges disambiguate user vs device groups even without a `type` field.
        let del_device = gtype.map(|t| t == 1).unwrap_or(n > 0 && n < USER_GROUP_GUID_BASE);
        let del_user = gtype.map(|t| t == 0).unwrap_or(n > USER_GROUP_GUID_BASE);
        if del_device {
            if let Some(gid) = dg_id(&g) {
                let _ = sqlx::query("UPDATE devices SET device_group_id = NULL WHERE device_group_id = ?").bind(gid).execute(&pool).await;
                let _ = sqlx::query("DELETE FROM device_groups WHERE id = ?").bind(gid).execute(&pool).await;
            }
        }
        if del_user {
            if let Some(gid) = ug_id(&g) {
                let _ = sqlx::query("DELETE FROM user_group_members WHERE group_id = ?").bind(gid).execute(&pool).await;
                let _ = sqlx::query("DELETE FROM user_group_device_groups WHERE group_id = ?").bind(gid).execute(&pool).await;
                let _ = sqlx::query("DELETE FROM user_groups WHERE id = ?").bind(gid).execute(&pool).await;
            }
        }
    }
    Json(json!({})).into_response()
}

/// GET /api/user-groups/{guid}
pub async fn user_group_get(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "groups").await { return r; }
    let Some(gid) = ug_id(&guid) else { return jerr("Cannot find this group.").into_response() };
    let Some(name) = sqlx::query_scalar::<_, String>("SELECT name FROM user_groups WHERE id = ?")
        .bind(gid).fetch_optional(&pool).await.ok().flatten()
    else {
        return jerr("Cannot find this group.").into_response();
    };
    let members = sqlx::query("SELECT u.id, u.name FROM user_group_members m JOIN users u ON u.id = m.user_id WHERE m.group_id = ? ORDER BY u.id")
        .bind(gid).fetch_all(&pool).await.unwrap_or_default();
    let users: Vec<Value> = members.iter().map(|r| json!({"guid": r.get::<i64, _>("id").to_string(), "name": r.get::<String, _>("name")})).collect();
    Json(json!({ "guid": ug_guid(gid), "name": name, "users": users })).into_response()
}

/// POST /api/user-groups/{guid}  (add users; body users:[guid...] or array)
pub async fn user_group_add(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "groups").await { return r; }
    let Some(gid) = ug_id(&guid) else { return jerr("Cannot find this group.").into_response() };
    let v = parse_body(&body);
    for g in list_of(&v, &["users", "rows", "guids"]) {
        if let Ok(uid) = g.trim().parse::<i64>() {
            let _ = sqlx::query("INSERT OR IGNORE INTO user_group_members (group_id, user_id) VALUES (?, ?)")
                .bind(gid).bind(uid).execute(&pool).await;
        }
    }
    Json(json!({})).into_response()
}

/// GET /api/device-groups/{guid}
pub async fn device_group_get(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "groups").await { return r; }
    let Some(gid) = dg_id(&guid) else { return jerr("Cannot find this group.").into_response() };
    let Some(name) = sqlx::query_scalar::<_, String>("SELECT name FROM device_groups WHERE id = ?")
        .bind(gid).fetch_optional(&pool).await.ok().flatten()
    else {
        return jerr("Cannot find this group.").into_response();
    };
    let devices = sqlx::query("SELECT id, hostname FROM devices WHERE device_group_id = ? ORDER BY id")
        .bind(gid).fetch_all(&pool).await.unwrap_or_default();
    let devs: Vec<Value> = devices.iter().map(|r| json!({"guid": r.get::<String, _>("id"), "id": r.get::<String, _>("id"), "device_name": r.get::<String, _>("hostname")})).collect();
    Json(json!({ "guid": gid.to_string(), "name": name, "devices": devs })).into_response()
}

/// POST /api/device-groups/{guid}  (add devices)
pub async fn device_group_add(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "groups").await { return r; }
    let Some(gid) = dg_id(&guid) else { return jerr("Cannot find this group.").into_response() };
    let v = parse_body(&body);
    for d in list_of(&v, &["devices", "rows", "guids", "peers"]) {
        let _ = sqlx::query("UPDATE devices SET device_group_id = ? WHERE id = ?")
            .bind(gid).bind(&d).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

/// DELETE /api/device-groups/{guid}/devices  body devices:[id...]
pub async fn device_group_remove(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "groups").await { return r; }
    let Some(gid) = dg_id(&guid) else { return jerr("Cannot find this group.").into_response() };
    let v = parse_body(&body);
    for d in list_of(&v, &["devices", "rows", "guids", "peers"]) {
        let _ = sqlx::query("UPDATE devices SET device_group_id = NULL WHERE id = ? AND device_group_id = ?")
            .bind(&d).bind(gid).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

// ---------------------------------------------------------------------------
// devices (console side): peer update/enable/delete/note
// ---------------------------------------------------------------------------

/// PUT /api/peer  {guid, note?, device_name?, device_username?, user_name?, device_group_name?, strategy_name?}
pub async fn peer_update(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "devices").await { return r; }
    let v = parse_body(&body);
    let Some(id) = v.get("guid").and_then(|x| x.as_str()).map(|s| s.to_string()).filter(|s| !s.is_empty()) else {
        return jerr("missing guid").into_response();
    };
    if device_by_id(&pool, &id).await.ok().flatten().is_none() {
        return jerr("Device not found").into_response();
    }
    let t = now();
    if let Some(name) = v.get("device_name").and_then(|x| x.as_str()) {
        let _ = sqlx::query("UPDATE devices SET hostname = ?, updated_at = ? WHERE id = ?").bind(name).bind(t).bind(&id).execute(&pool).await;
    }
    if let Some(name) = v.get("device_username").and_then(|x| x.as_str()) {
        let _ = sqlx::query("UPDATE devices SET username = ?, updated_at = ? WHERE id = ?").bind(name).bind(t).bind(&id).execute(&pool).await;
    }
    if let Some(note) = v.get("note").and_then(|x| x.as_str()) {
        let _ = sqlx::query("UPDATE devices SET note = ?, updated_at = ? WHERE id = ?").bind(note).bind(t).bind(&id).execute(&pool).await;
    }
    if let Some(uname) = v.get("user_name").and_then(|x| x.as_str()) {
        let uid: Option<i64> = if uname.trim().is_empty() {
            None
        } else {
            match user_by_name(&pool, uname.trim()).await.ok().flatten() {
                Some(u) => Some(u.id),
                None => return jerr("User not found").into_response(),
            }
        };
        let _ = sqlx::query("UPDATE devices SET user_id = ?, updated_at = ? WHERE id = ?").bind(uid).bind(t).bind(&id).execute(&pool).await;
    }
    if let Some(gname) = v.get("device_group_name").and_then(|x| x.as_str()) {
        let gid: Option<i64> = if gname.trim().is_empty() {
            None
        } else {
            let found: Option<i64> = sqlx::query_scalar("SELECT id FROM device_groups WHERE name = ?")
                .bind(gname.trim()).fetch_optional(&pool).await.ok().flatten();
            match found {
                Some(g) => Some(g),
                None => match sqlx::query("INSERT INTO device_groups (name, created_at) VALUES (?, ?)").bind(gname.trim()).bind(t).execute(&pool).await {
                    Ok(r) => Some(r.last_insert_rowid()),
                    Err(_) => None,
                },
            }
        };
        let _ = sqlx::query("UPDATE devices SET device_group_id = ?, updated_at = ? WHERE id = ?").bind(gid).bind(t).bind(&id).execute(&pool).await;
    }
    if let Some(sname) = v.get("strategy_name").and_then(|x| x.as_str()) {
        let sid = find_strategy(&pool, sname).await;
        let _ = sqlx::query("UPDATE devices SET strategy_id = ?, updated_at = ? WHERE id = ?").bind(sid).bind(t).bind(&id).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

/// PUT /api/enable-peers {rows:[guid...], disable:bool} — devices have no disabled flag; accept.
pub async fn enable_peers(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "devices").await { return r; }
    Json(json!({})).into_response()
}

/// DELETE /api/devices  body {guids:[...]}
pub async fn devices_delete_batch(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "devices").await { return r; }
    let v = parse_body(&body);
    for g in list_of(&v, &["guids", "rows", "ids"]) {
        let _ = sqlx::query("DELETE FROM devices WHERE id = ?").bind(&g).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

/// DELETE /api/devices/{guid}
pub async fn device_delete_one(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "devices").await { return r; }
    let _ = sqlx::query("DELETE FROM devices WHERE id = ?").bind(&guid).execute(&pool).await;
    Json(json!({})).into_response()
}

/// PUT /api/devices/note {rows/guids/ids:[id...], note}
pub async fn devices_note(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "devices").await { return r; }
    let v = parse_body(&body);
    let note = sv(&v, "note");
    for g in list_of(&v, &["rows", "guids", "ids"]) {
        let _ = sqlx::query("UPDATE devices SET note = ?, updated_at = ? WHERE id = ?")
            .bind(&note).bind(now()).bind(&g).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

// ---------------------------------------------------------------------------
// strategies
// ---------------------------------------------------------------------------

const DEFAULT_STRATEGY_OPTIONS: [&str; 27] = [
    "allow-hide-cm", "direct-server", "whitelist", "enable-remote-printer", "temporary-password-length",
    "enable-clipboard", "allow-numeric-one-time-password", "enable-audio", "allow-auto-disconnect",
    "auto-disconnect-timeout", "enable-lan-discovery", "enable-tunnel", "enable-block-input",
    "enable-camera", "enable-privacy-mode", "verification-method", "id-whitelist",
    "enable-remote-restart", "enable-file-transfer", "enable-record-session", "approve-mode",
    "access-mode", "enable-terminal", "direct-access-port", "allow-remove-wallpaper",
    "allow-remote-config-modification", "enable-keyboard",
];

/// Make sure the built-in "Default" strategy row exists (official console always lists it).
async fn ensure_default_strategy(pool: &SqlitePool) -> Option<i64> {
    if let Some(id) = find_strategy(pool, "Default").await {
        return Some(id);
    }
    match sqlx::query("INSERT INTO strategies (name, config_options, extra, updated_at) VALUES ('Default', '{}', '{}', ?)")
        .bind(now())
        .execute(pool)
        .await
    {
        Ok(r) => Some(r.last_insert_rowid()),
        Err(_) => find_strategy(pool, "Default").await,
    }
}

/// GET /api/strategies -> [{guid,name,status,peer_count}]
pub async fn strategies_list(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "strategies").await { return r; }
    let _ = ensure_default_strategy(&pool).await;
    let rows = sqlx::query("SELECT id, name, enabled FROM strategies ORDER BY id").fetch_all(&pool).await.unwrap_or_default();
    let mut data: Vec<Value> = Vec::new();
    for r in rows.iter() {
        let id: i64 = r.get("id");
        let peers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices WHERE strategy_id = ?")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap_or(0);
        data.push(json!({
            "guid": id.to_string(),
            "name": r.get::<String, _>("name"),
            "status": r.get::<i64, _>("enabled") != 0,
            "peer_count": peers,
        }));
    }
    Json(json!(data)).into_response()
}

/// GET /api/strategy?guid=
pub async fn strategy_get(State(pool): State<SqlitePool>, headers: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "strategies").await { return r; }
    let guid = q.get("guid").cloned().unwrap_or_default();
    let Ok(id) = guid.trim().parse::<i64>() else { return jerr("Strategy not found").into_response() };
    let row = sqlx::query("SELECT id, name, config_options, extra, updated_at FROM strategies WHERE id = ?")
        .bind(id).fetch_optional(&pool).await.ok().flatten();
    let Some(r) = row else { return jerr("Strategy not found").into_response() };
    let cfg: Value = serde_json::from_str(&r.get::<String, _>("config_options")).unwrap_or_else(|_| json!({}));
    let extra: Value = serde_json::from_str(&r.get::<String, _>("extra")).unwrap_or_else(|_| json!({}));
    let opts = json!({
        "config_options": if cfg.is_object() { cfg } else { json!({}) },
        "extra": if extra.is_object() { extra } else { json!({}) },
    })
    .to_string();
    Json(json!({
        "guid": id.to_string(),
        "name": r.get::<String, _>("name"),
        "modified_at": r.get::<i64, _>("updated_at"),
        "options": opts,
    })).into_response()
}

/// PUT /api/strategy?guid=  — body {config_options: {...}, extra: {...}}
pub async fn strategy_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    body: String,
) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "strategies").await { return r; }
    let v = parse_body(&body);
    let id = id_of(&v, "guid")
        .or_else(|| q.get("guid").and_then(|x| x.trim().parse::<i64>().ok()));
    let Some(id) = id else { return jerr("Strategy not found").into_response() };
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
        if sqlx::query("UPDATE strategies SET name = ? WHERE id = ?").bind(name.trim()).bind(id).execute(&pool).await.is_err() {
            return jerr("Strategy already exists").into_response();
        }
    }
    // Also accept the legacy {options: "{...}"} string form.
    let opts_obj: Value = match v.get("options") {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({})),
        Some(o @ Value::Object(_)) => o.clone(),
        _ => v.clone(),
    };
    if let Some(cfg) = opts_obj.get("config_options") {
        if cfg.is_object() {
            let _ = sqlx::query("UPDATE strategies SET config_options = ? WHERE id = ?")
                .bind(cfg.to_string()).bind(id).execute(&pool).await;
        }
    }
    if let Some(extra) = opts_obj.get("extra") {
        if extra.is_object() {
            let _ = sqlx::query("UPDATE strategies SET extra = ? WHERE id = ?")
                .bind(extra.to_string()).bind(id).execute(&pool).await;
        }
    }
    let _ = sqlx::query("UPDATE strategies SET updated_at = ? WHERE id = ?").bind(now()).bind(id).execute(&pool).await;
    Json(json!(true)).into_response()
}

/// PUT /api/strategy/status?guid= — body is the boolean `data` (enable), also
/// accept {"enable": bool} / {"status": bool} for robustness.
pub async fn strategy_status(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    body: String,
) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "strategies").await { return r; }
    let v = parse_body(&body);
    let id = id_of(&v, "guid")
        .or_else(|| q.get("guid").and_then(|x| x.trim().parse::<i64>().ok()));
    let Some(id) = id else { return jerr("Strategy not found").into_response() };
    let enable = match &v {
        Value::Bool(b) => *b,
        Value::String(s) => truthy(s),
        Value::Object(_) => v
            .get("enable")
            .or_else(|| v.get("status"))
            .map(|x| x.as_bool().unwrap_or_else(|| truthy(x.as_str().unwrap_or(""))))
            .unwrap_or(true),
        _ => true,
    };
    let _ = sqlx::query("UPDATE strategies SET enabled = ? WHERE id = ?")
        .bind(if enable { 1i64 } else { 0i64 }).bind(id).execute(&pool).await;
    Json(json!({})).into_response()
}

/// PUT /api/strategy/op — copy/rename operations from the strategy left menu.
pub async fn strategy_op(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "strategies").await { return r; }
    let v = parse_body(&body);
    let op_name = {
        let o = sv(&v, "op");
        if o.is_empty() { sv(&v, "action") } else { o }
    };
    let src = id_of(&v, "guid").or_else(|| id_of(&v, "id"));
    let name = sv(&v, "name");
    let new_name = {
        let n = sv(&v, "new_name");
        if n.is_empty() { sv(&v, "newName") } else { n }
    };
    let t = now();
    match op_name.as_str() {
        "new" | "create" | "add" => {
            if name.trim().is_empty() {
                return jerr("Strategy name is empty").into_response();
            }
            let res = sqlx::query("INSERT INTO strategies (name, config_options, extra, updated_at) VALUES (?, '{}', '{}', ?)")
                .bind(name.trim())
                .bind(t)
                .execute(&pool)
                .await;
            if res.is_err() {
                return jerr("Strategy already exists").into_response();
            }
        }
        "copy" | "duplicate" | "clone" => {
            if let Some(sid) = src {
                let row = sqlx::query("SELECT name, config_options, extra FROM strategies WHERE id = ?").bind(sid).fetch_optional(&pool).await.ok().flatten();
                if let Some(r) = row {
                    // Official UI sends the requested new name in `name`.
                    let target = if !name.trim().is_empty() {
                        name.trim().to_string()
                    } else if !new_name.trim().is_empty() {
                        new_name.trim().to_string()
                    } else {
                        format!("{}-copy", r.get::<String, _>("name"))
                    };
                    let _ = sqlx::query("INSERT INTO strategies (name, config_options, extra, updated_at) VALUES (?, ?, ?, ?)")
                        .bind(&target)
                        .bind(r.get::<String, _>("config_options"))
                        .bind(r.get::<String, _>("extra"))
                        .bind(t)
                        .execute(&pool).await;
                }
            }
        }
        "rename" => {
            if let Some(sid) = src {
                let target = if new_name.is_empty() { name.clone() } else { new_name.clone() };
                if !target.is_empty() {
                    if sqlx::query("UPDATE strategies SET name = ?, updated_at = ? WHERE id = ?").bind(&target).bind(t).bind(sid).execute(&pool).await.is_err() {
                        return jerr("Strategy already exists").into_response();
                    }
                }
            }
        }
        "delete" => {
            if let Some(sid) = src {
                let _ = sqlx::query("UPDATE users SET strategy_id = NULL WHERE strategy_id = ?").bind(sid).execute(&pool).await;
                let _ = sqlx::query("UPDATE devices SET strategy_id = NULL WHERE strategy_id = ?").bind(sid).execute(&pool).await;
                let _ = sqlx::query("UPDATE device_groups SET strategy_id = NULL WHERE strategy_id = ?").bind(sid).execute(&pool).await;
                let _ = sqlx::query("DELETE FROM strategies WHERE id = ?").bind(sid).execute(&pool).await;
            }
        }
        _ => {}
    }
    Json(json!({})).into_response()
}

/// POST /api/strategies/assign — {strategy: name|guid, devices?: [guid], users?: [guid], groups?: [guid]}
pub async fn strategies_assign(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "strategies").await { return r; }
    let v = parse_body(&body);
    let strategy_ref = sv(&v, "strategy");
    let sid: Option<i64> = if strategy_ref.trim().is_empty() {
        None
    } else {
        let found: Option<i64> = if let Ok(id) = strategy_ref.trim().parse::<i64>() {
            sqlx::query_scalar::<_, i64>("SELECT id FROM strategies WHERE id = ?")
                .bind(id)
                .fetch_optional(&pool)
                .await
                .ok()
                .flatten()
        } else {
            find_strategy(&pool, &strategy_ref).await
        };
        match found {
            Some(id) => Some(id),
            None => return jerr("Strategy not found").into_response(),
        }
    };
    for g in list_of(&v, &["devices", "peers"]) {
        let _ = sqlx::query("UPDATE devices SET strategy_id = ?, updated_at = ? WHERE id = ?").bind(sid).bind(now()).bind(&g).execute(&pool).await;
    }
    for g in list_of(&v, &["users"]) {
        if let Ok(uid) = g.trim().parse::<i64>() {
            let _ = sqlx::query("UPDATE users SET strategy_id = ? WHERE id = ?").bind(sid).bind(uid).execute(&pool).await;
        }
    }
    for g in list_of(&v, &["groups", "device_groups"]) {
        if let Ok(gid) = g.trim().parse::<i64>() {
            let _ = sqlx::query("UPDATE device_groups SET strategy_id = ? WHERE id = ?").bind(sid).bind(gid).execute(&pool).await;
        }
    }
    Json(json!({})).into_response()
}

/// GET /api/strategy/options — JSON string with the 27 default config option keys.
pub async fn strategy_options(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "strategies").await { return r; }
    let mut map = Map::new();
    for k in DEFAULT_STRATEGY_OPTIONS {
        map.insert(k.to_string(), json!(""));
    }
    let s = json!({ "config_options": Value::Object(map) }).to_string();
    Json(json!(s)).into_response()
}

// ---------------------------------------------------------------------------
// roles: admin-roles / control-roles (mapped onto our roles table)
// ---------------------------------------------------------------------------

pub async fn admin_roles_list(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    roles_list_impl(&pool, "admin").await.into_response()
}
pub async fn control_roles_list(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    roles_list_impl(&pool, "control").await.into_response()
}

/// Map official permission ids (module << 8 | level) to our console scope names
/// so console operators granted an official admin role get working scopes.
fn official_scopes_from_perms(perms: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(a) = perms.as_array() {
        for p in a {
            let Some(id) = p.as_i64() else { continue };
            let module = (id >> 8) & 0xFF;
            let name = match module {
                0x01 => "users",
                0x02 => "devices",
                0x03 | 0x04 => "groups",
                0x05 => "audits",
                0x06 => "strategies",
                0x07 => "clientgen",
                0x08 => "roles",
                _ => "",
            };
            if !name.is_empty() && !out.iter().any(|x| x == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

fn admin_role_item(id: i64, r: &SqliteRow, perms: &Value, cnt: i64) -> Value {
    let perms_arr = if perms.is_array() {
        perms.clone()
    } else {
        perms.get("perms").cloned().filter(|x| x.is_array()).unwrap_or_else(|| json!([]))
    };
    json!({
        "guid": id.to_string(),
        "name": r.get::<String, _>("name"),
        "note": r.get::<String, _>("note"),
        "type": perms.get("type").and_then(|x| x.as_i64()).unwrap_or(1),
        "permissions": perms_arr,
        "permissions_list": [],
        "user_groups": perms.get("user_groups").cloned().unwrap_or_else(|| json!([])),
        "device_groups": perms.get("device_groups").cloned().unwrap_or_else(|| json!([])),
        "unassigned": perms.get("unassigned").and_then(|x| x.as_bool()).unwrap_or(false),
        "groups": [],
        "user_count": cnt,
        "users": [],
    })
}

fn control_role_item(id: i64, r: &SqliteRow, perms: &Value, cnt: i64) -> Value {
    let info = perms.get("info").cloned().unwrap_or_else(|| json!({ "proto": [] }));
    let status = match perms.get("status") {
        Some(Value::Bool(b)) => if *b { 1 } else { 0 },
        Some(Value::Number(n)) => n.as_i64().unwrap_or(1),
        _ => 1,
    };
    json!({
        "guid": id.to_string(),
        "name": r.get::<String, _>("name"),
        "note": r.get::<String, _>("note"),
        "status": status,
        "user_count": cnt,
        "info": info,
    })
}

async fn roles_list_impl(pool: &SqlitePool, kind: &str) -> Json<Value> {
    let rows = sqlx::query("SELECT * FROM roles WHERE kind = ? ORDER BY id").bind(kind).fetch_all(pool).await.unwrap_or_default();
    let mut data = Vec::new();
    for r in rows.iter() {
        let id: i64 = r.get("id");
        let cnt: i64 = sqlx::query_scalar(if kind == "admin" {
            "SELECT COUNT(*) FROM users WHERE admin_role_id = ?"
        } else {
            "SELECT COUNT(*) FROM users WHERE control_role_id = ?"
        })
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap_or(0);
        let perms: Value = serde_json::from_str(&r.get::<String, _>("permissions")).unwrap_or_else(|_| json!({}));
        let item = if kind == "admin" {
            admin_role_item(id, r, &perms, cnt)
        } else {
            control_role_item(id, r, &perms, cnt)
        };
        data.push(item);
    }
    Json(json!({ "data": data, "total": data.len() }))
}

async fn role_get_impl(pool: &SqlitePool, kind: &str, guid: &str) -> Json<Value> {
    let Ok(id) = guid.trim().parse::<i64>() else { return jerr("Role not found") };
    let row = sqlx::query("SELECT * FROM roles WHERE id = ? AND kind = ?").bind(id).bind(kind).fetch_optional(pool).await.ok().flatten();
    let Some(r) = row else { return jerr("Role not found") };
    let perms: Value = serde_json::from_str(&r.get::<String, _>("permissions")).unwrap_or_else(|_| json!({}));
    let cnt: i64 = sqlx::query_scalar(if kind == "admin" {
        "SELECT COUNT(*) FROM users WHERE admin_role_id = ?"
    } else {
        "SELECT COUNT(*) FROM users WHERE control_role_id = ?"
    })
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap_or(0);
    if kind == "admin" {
        Json(admin_role_item(id, &r, &perms, cnt))
    } else {
        Json(control_role_item(id, &r, &perms, cnt))
    }
}

pub async fn admin_role_get(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    role_get_impl(&pool, "admin", &guid).await.into_response()
}
pub async fn control_role_get(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    role_get_impl(&pool, "control", &guid).await.into_response()
}

async fn role_create_impl(pool: &SqlitePool, kind: &str, body: &str) -> Json<Value> {
    let v = parse_body(body);
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() {
        return jerr("Role name is empty");
    }
    let stored = if kind == "admin" {
        let perms_val = v.get("permissions").cloned().unwrap_or_else(|| json!([]));
        let scopes = official_scopes_from_perms(&perms_val);
        json!({
            "scopes": scopes,
            "perms": perms_val,
            "type": v.get("type").cloned().unwrap_or(json!(1)),
            "user_groups": v.get("user_groups").cloned().unwrap_or_else(|| json!([])),
            "device_groups": v.get("device_groups").cloned().unwrap_or_else(|| json!([])),
            "unassigned": v.get("unassigned").cloned().unwrap_or(json!(false)),
        })
    } else {
        let info = v.get("info").cloned().unwrap_or_else(|| json!({ "proto": [] }));
        json!({ "info": info, "status": 1 })
    };
    let res = sqlx::query("INSERT INTO roles (name, kind, permissions, note, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(&name)
        .bind(kind)
        .bind(stored.to_string())
        .bind(sv(&v, "note"))
        .bind(now())
        .execute(pool)
        .await;
    match res {
        Ok(r) => Json(json!({ "guid": r.last_insert_rowid().to_string() })),
        Err(_) => jerr("Role already exists"),
    }
}

pub async fn admin_role_create(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    role_create_impl(&pool, "admin", &body).await.into_response()
}
pub async fn control_role_create(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    role_create_impl(&pool, "control", &body).await.into_response()
}

async fn role_update_impl(pool: &SqlitePool, kind: &str, id: i64, body: &str) -> Json<Value> {
    let v = parse_body(body);
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
        let _ = sqlx::query("UPDATE roles SET name = ? WHERE id = ? AND kind = ?").bind(name.trim()).bind(id).bind(kind).execute(pool).await;
    }
    if let Some(note) = v.get("note").and_then(|x| x.as_str()) {
        let _ = sqlx::query("UPDATE roles SET note = ? WHERE id = ? AND kind = ?").bind(note).bind(id).bind(kind).execute(pool).await;
    }
    // Merge structured payload fields into the stored JSON.
    let cur: Value = sqlx::query_scalar::<_, String>("SELECT permissions FROM roles WHERE id = ? AND kind = ?")
        .bind(id)
        .bind(kind)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({}));
    let mut obj = if cur.is_object() { cur.as_object().cloned().unwrap_or_default() } else { Map::new() };
    let mut changed = false;
    if kind == "admin" {
        if let Some(p) = v.get("permissions") {
            obj.insert("perms".into(), p.clone());
            obj.insert("scopes".into(), json!(official_scopes_from_perms(p)));
            changed = true;
        }
        for k in ["type", "user_groups", "device_groups", "unassigned"] {
            if let Some(x) = v.get(k) {
                obj.insert(k.to_string(), x.clone());
                changed = true;
            }
        }
    } else {
        if let Some(info) = v.get("info") {
            obj.insert("info".into(), info.clone());
            changed = true;
        }
        if let Some(st) = v.get("status") {
            obj.insert("status".into(), st.clone());
            changed = true;
        }
    }
    if changed {
        let _ = sqlx::query("UPDATE roles SET permissions = ? WHERE id = ? AND kind = ?")
            .bind(Value::Object(obj).to_string())
            .bind(id)
            .bind(kind)
            .execute(pool)
            .await;
    }
    crate::auth::invalidate_role_scopes(id);
    Json(json!({}))
}

pub async fn admin_role_update(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    let Ok(id) = guid.trim().parse::<i64>() else { return jerr("Role not found").into_response() };
    role_update_impl(&pool, "admin", id, &body).await.into_response()
}
pub async fn control_role_update(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    let Ok(id) = guid.trim().parse::<i64>() else { return jerr("Role not found").into_response() };
    role_update_impl(&pool, "control", id, &body).await.into_response()
}

async fn role_delete_impl(pool: &SqlitePool, kind: &str, id: i64) -> Json<Value> {
    if kind == "admin" {
        let _ = sqlx::query("UPDATE users SET admin_role_id = NULL WHERE admin_role_id = ?").bind(id).execute(pool).await;
    } else {
        let _ = sqlx::query("UPDATE users SET control_role_id = NULL WHERE control_role_id = ?").bind(id).execute(pool).await;
    }
    let _ = sqlx::query("DELETE FROM roles WHERE id = ? AND kind = ?").bind(id).bind(kind).execute(pool).await;
    crate::auth::invalidate_role_scopes(id);
    Json(json!({}))
}

/// DELETE /api/admin-roles or /api/admin-roles/{guid}
pub async fn admin_role_delete(State(pool): State<SqlitePool>, headers: HeaderMap, body: String, path: Option<Path<String>>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    let v = parse_body(&body);
    let mut ids: Vec<i64> = list_of(&v, &["rows", "guids", "keys"]).into_iter().filter_map(|s| s.parse().ok()).collect();
    if let Some(g) = id_of(&v, "guid") {
        ids.push(g);
    }
    if let Some(Path(p)) = path {
        if let Ok(id) = p.trim().parse::<i64>() {
            ids.push(id);
        }
    }
    for id in ids {
        let _ = role_delete_impl(&pool, "admin", id).await;
    }
    Json(json!({})).into_response()
}

pub async fn admin_role_delete_path(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>) -> Response {
    admin_role_delete(State(pool), headers, String::new(), Some(Path(guid))).await
}
pub async fn admin_role_delete_root(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    admin_role_delete(State(pool), headers, body, None).await
}

pub async fn control_role_delete(State(pool): State<SqlitePool>, headers: HeaderMap, body: String, path: Option<Path<String>>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    let v = parse_body(&body);
    let mut ids: Vec<i64> = list_of(&v, &["rows", "guids", "keys"]).into_iter().filter_map(|s| s.parse().ok()).collect();
    if let Some(g) = id_of(&v, "guid") {
        ids.push(g);
    }
    if let Some(Path(p)) = path {
        if let Ok(id) = p.trim().parse::<i64>() {
            ids.push(id);
        }
    }
    for id in ids {
        let _ = role_delete_impl(&pool, "control", id).await;
    }
    Json(json!({})).into_response()
}

pub async fn control_role_delete_path(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>) -> Response {
    control_role_delete(State(pool), headers, String::new(), Some(Path(guid))).await
}
pub async fn control_role_delete_root(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    control_role_delete(State(pool), headers, body, None).await
}

async fn role_users_change(pool: &SqlitePool, kind: &str, role_guid: &str, body: &str, add: bool) -> Json<Value> {
    let Ok(rid) = role_guid.trim().parse::<i64>() else { return jerr("Role not found") };
    let v = parse_body(body);
    let col = if kind == "admin" { "admin_role_id" } else { "control_role_id" };
    for g in list_of(&v, &["users", "rows", "guids", "keys"]) {
        if let Ok(uid) = g.trim().parse::<i64>() {
            let val: Option<i64> = if add { Some(rid) } else { None };
            let _ = sqlx::query(&format!("UPDATE users SET {col} = ? WHERE id = ?"))
                .bind(val)
                .bind(uid)
                .execute(pool)
                .await;
        }
    }
    Json(json!({}))
}

pub async fn admin_role_users_add(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    role_users_change(&pool, "admin", &guid, &body, true).await.into_response()
}
pub async fn admin_role_users_remove(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    role_users_change(&pool, "admin", &guid, &body, false).await.into_response()
}
pub async fn control_role_users_add(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    role_users_change(&pool, "control", &guid, &body, true).await.into_response()
}
pub async fn control_role_users_remove(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    role_users_change(&pool, "control", &guid, &body, false).await.into_response()
}
pub async fn control_role_users_remove_root(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    let v = parse_body(&body);
    let role = id_of(&v, "role").or_else(|| id_of(&v, "role_guid"));
    let Some(rid) = role else { return jerr("Role not found").into_response() };
    for g in list_of(&v, &["users", "rows", "guids", "keys"]) {
        if let Ok(uid) = g.trim().parse::<i64>() {
            let _ = sqlx::query("UPDATE users SET control_role_id = NULL WHERE id = ? AND control_role_id = ?")
                .bind(uid).bind(rid).execute(&pool).await;
        }
    }
    Json(json!({})).into_response()
}

/// PUT /api/control-roles/enable {guids:[...], disable:bool}
pub async fn control_role_enable(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "roles").await { return r; }
    let v = parse_body(&body);
    let disable = crate::util::sb(&v, "disable");
    for g in list_of(&v, &["guids", "rows", "keys"]) {
        let Ok(id) = g.trim().parse::<i64>() else { continue };
        let cur: Value = sqlx::query_scalar::<_, String>("SELECT permissions FROM roles WHERE id = ? AND kind = 'control'")
            .bind(id)
            .fetch_optional(&pool)
            .await
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or_else(|| json!({}));
        let mut obj = if cur.is_object() { cur.as_object().cloned().unwrap_or_default() } else { Map::new() };
        obj.insert("status".into(), json!(if disable { 0 } else { 1 }));
        let _ = sqlx::query("UPDATE roles SET permissions = ? WHERE id = ? AND kind = 'control'")
            .bind(Value::Object(obj).to_string())
            .bind(id)
            .execute(&pool)
            .await;
    }
    Json(json!({})).into_response()
}

// ---------------------------------------------------------------------------
// settings / team / smtp / keypair / geo / execute
// ---------------------------------------------------------------------------

/// PUT /api/settings — body: flat map of official setting keys to string values.
pub async fn settings_put(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let v = parse_body(&body);
    if let Some(map) = v.as_object() {
        for (k, val) in map {
            let s = match val {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            apply_official_setting(&pool, k, &s).await;
        }
    }
    Json(json!({})).into_response()
}

/// GET /api/team/info
pub async fn team_info_get(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let saved = crate::model::json_setting(&pool, "off:team_info").await;
    if saved.is_object() {
        Json(saved).into_response()
    } else {
        Json(json!({})).into_response()
    }
}

/// PUT /api/team/info — store team/smtp/ldap blobs for round-trip; mirror SMTP into our smtp setting.
pub async fn team_info_put(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let v = parse_body(&body);
    if let Some(smtp) = v.get("smtp") {
        if smtp.is_object() {
            let mut s = smtp.clone();
            if s.get("password").and_then(|x| x.as_str()).map(|p| !p.is_empty()).unwrap_or(false) {
                let _ = set_setting(&pool, "smtp", &s.to_string()).await;
            } else {
                let old = crate::model::json_setting(&pool, "smtp").await;
                if let Some(pw) = old.get("password") {
                    s["password"] = pw.clone();
                    let _ = set_setting(&pool, "smtp", &s.to_string()).await;
                }
            }
        }
    }
    let _ = set_setting(&pool, "off:team_info", &v.to_string()).await;
    Json(json!({})).into_response()
}

/// POST /api/smtp/validate — accepts either a full SMTP config or {} (validate stored); returns bool.
pub async fn smtp_validate(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let v = parse_body(&body);
    if v.as_object().map(|o| o.is_empty()).unwrap_or(true) {
        return Json(json!(false)).into_response();
    }
    // Accept a few shapes: {host,port,username,password,from/email,...} or {smtp:{...}}
    let cfg = if let Some(inner) = v.get("smtp") { inner.clone() } else { v };
    let host = sv(&cfg, "host");
    if host.trim().is_empty() {
        return Json(json!(false)).into_response();
    }
    let mut s = cfg.clone();
    if s.get("from").and_then(|x| x.as_str()).map(|x| x.is_empty()).unwrap_or(true) {
        let email = sv(&cfg, "email");
        if !email.is_empty() {
            s["from"] = json!(email);
        }
    }
    let old = crate::model::json_setting(&pool, "smtp").await;
    if s.get("password").and_then(|x| x.as_str()).map(|p| p.is_empty() || p == "********").unwrap_or(true) {
        if let Some(pw) = old.get("password") {
            s["password"] = pw.clone();
        }
    }
    let _ = set_setting(&pool, "smtp", &s.to_string()).await;
    let to = {
        let f = sv(&s, "from");
        if f.is_empty() { sv(&s, "username") } else { f }
    };
    if to.is_empty() {
        return Json(json!(false)).into_response();
    }
    match crate::smtp::send(&pool, &to, "RustDesk SMTP validate", "SMTP configuration test.").await {
        Ok(()) => Json(json!(true)).into_response(),
        Err(e) => {
            log::warn!("compat smtp validate failed: {e}");
            Json(json!(false)).into_response()
        }
    }
}

/// GET /api/keypair
pub async fn keypair_get(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    Json(json!({
        "pri_key": "",
        "pub_key": setting(&pool, "hbbs_public_key").await.unwrap_or_default(),
    })).into_response()
}

/// POST /api/keypair — reset; PUT — update. The hbbs key lives with hbbs; accept and store the
/// public key if one is supplied.
pub async fn keypair_reset(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let new_pub = base64_pubkey(&rand_token(32));
    let _ = set_setting(&pool, "hbbs_public_key", &new_pub).await;
    Json(json!({ "pri_key": "", "pub_key": new_pub })).into_response()
}

fn base64_pubkey(_seed: &str) -> String {
    use base64::Engine;
    let mut b = [0u8; 32];
    let seed = rand_token(32);
    if let Ok(raw) = hex::decode(&seed[..64.min(seed.len())]) {
        let n = raw.len().min(32);
        b[..n].copy_from_slice(&raw[..n]);
    }
    base64::engine::general_purpose::STANDARD.encode(b)
}

pub async fn keypair_put(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let v = parse_body(&body);
    if let Some(k) = v.as_str() {
        if !k.is_empty() {
            let _ = set_setting(&pool, "hbbs_public_key", k).await;
        }
    }
    Json(json!({})).into_response()
}

/// GET /api/geo -> saved overrides (array)
pub async fn geo_list(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let saved = crate::model::json_setting(&pool, "off:geo_overrides").await;
    if saved.is_array() {
        Json(saved).into_response()
    } else {
        Json(json!([])).into_response()
    }
}

/// PUT /api/geo — store overrides (array of {ip_or_domain, latitude, longitude, ...}).
pub async fn geo_put(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let v = parse_body(&body);
    let old = crate::model::json_setting(&pool, "off:geo_overrides").await;
    let mut arr = if old.is_array() { old.as_array().cloned().unwrap_or_default() } else { Vec::new() };
    if v.is_array() {
        arr = v.as_array().cloned().unwrap_or_default();
    } else if v.is_object() {
        arr.push(v);
    }
    let _ = set_setting(&pool, "off:geo_overrides", &Value::Array(arr).to_string()).await;
    Json(json!({})).into_response()
}

/// DELETE /api/geo — body: array of ip_or_domain
pub async fn geo_delete(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let v = parse_body(&body);
    let remove = list_of(&v, &["ip_or_domains", "keys", "rows"]);
    let old = crate::model::json_setting(&pool, "off:geo_overrides").await;
    if let Some(arr) = old.as_array() {
        let kept: Vec<Value> = arr
            .iter()
            .filter(|x| {
                let key = x.get("ip_or_domain").and_then(|y| y.as_str()).unwrap_or("");
                !remove.iter().any(|r| r == key)
            })
            .cloned()
            .collect();
        let _ = set_setting(&pool, "off:geo_overrides", &Value::Array(kept).to_string()).await;
    }
    Json(json!({})).into_response()
}

/// GET /api/geofile
pub async fn geofile_get() -> Response {
    jerr("File not found").into_response()
}

/// POST /api/execute — body is a JSON string e.g. "reload-geo".
pub async fn execute(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let v = parse_body(&body);
    let cmd = match &v {
        Value::String(s) => s.clone(),
        _ => return (StatusCode::UNPROCESSABLE_ENTITY, "expected a string").into_response(),
    };
    if cmd == "reload-geo" {
        log::info!("compat execute: reload-geo (no-op)");
    }
    Json(json!({})).into_response()
}

// ---------------------------------------------------------------------------
// OIDC settings
// ---------------------------------------------------------------------------

pub async fn oidc_settings_get(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let rows = sqlx::query("SELECT name, issuer, client_id, client_secret, scopes, enabled FROM oidc_providers ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap_or_default();
    let providers: Vec<Value> = rows
        .iter()
        .map(|r| {
            let secret: String = r.get("client_secret");
            json!({
                "name": r.get::<String, _>("name"),
                "issuer": r.get::<String, _>("issuer"),
                "client_id": r.get::<String, _>("client_id"),
                "client_secret": if secret.is_empty() { String::new() } else { "********".to_string() },
                "scopes": r.get::<String, _>("scopes"),
                "enabled": r.get::<i64, _>("enabled") != 0,
            })
        })
        .collect();
    Json(json!({ "trusted_origins": [], "use_avatar": true, "providers": providers })).into_response()
}

/// PUT /api/oidc/settings — replace providers from payload.providers (or array). Masked
/// ("********") or empty client_secret values keep the previously stored secret.
pub async fn oidc_settings_put(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let v = parse_body(&body);
    let Some(arr) = v.get("providers").and_then(|x| x.as_array()).cloned() else {
        return Json(json!({})).into_response();
    };
    let old: HashMap<String, String> = sqlx::query("SELECT name, client_secret FROM oidc_providers")
        .fetch_all(&pool)
        .await
        .unwrap_or_default()
        .iter()
        .map(|r| (r.get::<String, _>("name"), r.get::<String, _>("client_secret")))
        .collect();
    let _ = sqlx::query("DELETE FROM oidc_providers").execute(&pool).await;
    for p in arr {
        let name = sv(&p, "name").trim().to_string();
        let issuer = {
            let a = sv(&p, "issuer");
            if a.is_empty() { sv(&p, "discovery_url") } else { a }
        };
        if name.is_empty() || issuer.is_empty() {
            continue;
        }
        let scopes = {
            let s = sv(&p, "scopes");
            if s.is_empty() { "openid profile email".to_string() } else { s }
        };
        let mut secret = sv(&p, "client_secret");
        if secret.is_empty() || secret == "********" {
            if let Some(s) = old.get(&name) {
                secret = s.clone();
            }
        }
        let enabled = p
            .get("enabled")
            .map(|x| x.as_bool().unwrap_or_else(|| truthy(x.as_str().unwrap_or(""))))
            .unwrap_or(true);
        let _ = sqlx::query("INSERT OR REPLACE INTO oidc_providers (name, issuer, client_id, client_secret, scopes, enabled) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(&name)
            .bind(&issuer)
            .bind(sv(&p, "client_id"))
            .bind(&secret)
            .bind(&scopes)
            .bind(if enabled { 1i64 } else { 0i64 })
            .execute(&pool)
            .await;
    }
    Json(json!({})).into_response()
}


pub async fn oidc_settings_delete(State(pool): State<SqlitePool>, headers: HeaderMap, Path(name): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    let _ = sqlx::query("DELETE FROM oidc_providers WHERE name = ?").bind(&name).execute(&pool).await;
    Json(json!({})).into_response()
}

pub async fn oidc_settings_reorder(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "settings").await { return r; }
    Json(json!({})).into_response()
}

/// GET /api/oidc/login-options -> [] or [{name, ...}]
pub async fn oidc_login_options(State(pool): State<SqlitePool>) -> Response {
    let rows = sqlx::query("SELECT name FROM oidc_providers WHERE enabled = 1 ORDER BY id").fetch_all(&pool).await.unwrap_or_default();
    let data: Vec<Value> = rows.iter().map(|r| json!({ "name": r.get::<String, _>("name") })).collect();
    Json(json!(data)).into_response()
}

/// POST /api/oidc/link — link OIDC to an existing account (email based, requires login).
pub async fn oidc_link(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op(&pool, &headers).await { return r; }
    let v = parse_body(&body);
    let email = sv(&v, "email");
    if email.trim().is_empty() {
        return (StatusCode::UNPROCESSABLE_ENTITY, "missing field `email`").into_response();
    }
    jerr("OIDC account linking is not supported on this server; sign in with the OIDC button instead").into_response()
}

// ---------------------------------------------------------------------------
// invites
// ---------------------------------------------------------------------------

/// POST /api/invite — create user + invite link/email: accept {name,email,...} or {guid}.
pub async fn invite(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "users").await { return r; }
    let v = parse_body(&body);
    let email = sv(&v, "email").trim().to_string();
    let mut user_id = id_of(&v, "guid").or_else(|| id_of(&v, "user_id"));
    if user_id.is_none() && !email.is_empty() {
        if let Some(u) = user_by_name(&pool, &email).await.ok().flatten() {
            user_id = Some(u.id);
        } else {
            // Create a pending user for the invited email.
            let name = {
                let n = sv(&v, "name");
                if n.is_empty() {
                    email.split('@').next().unwrap_or("user").to_string()
                } else {
                    n
                }
            };
            let t = now();
            let res = sqlx::query(
                "INSERT INTO users (name, display_name, email, password_hash, status, is_admin, created_at, updated_at) VALUES (?, ?, ?, '', -1, 0, ?, ?)",
            )
            .bind(&name)
            .bind(&name)
            .bind(&email)
            .bind(t)
            .bind(t)
            .execute(&pool)
            .await;
            if let Ok(r) = res {
                user_id = Some(r.last_insert_rowid());
            }
        }
    }
    let Some(uid) = user_id else { return jerr("Invalid invite request").into_response() };
    let token = rand_token(24);
    let hash = sha256_hex(token.as_bytes());
    let t = now();
    let _ = sqlx::query("INSERT INTO invites (token_hash, user_id, email, expires_at, used, created_at) VALUES (?, ?, ?, ?, 0, ?)")
        .bind(&hash).bind(uid).bind(&email).bind(t + 7 * 86400).bind(t).execute(&pool).await;
    let base = setting(&pool, "api_base_url").await.unwrap_or_default().trim_end_matches('/').to_string();
    let url = format!("{base}/invite?token={token}");
    let _ = url;
    Json(json!({})).into_response()
}

/// POST /api/reinvite — resend; same as invite for an existing user guid.
pub async fn reinvite(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    invite(State(pool), headers, body).await
}

// ---------------------------------------------------------------------------
// AB extras (rules / batch ops / shared profiles / recycle bin)
// ---------------------------------------------------------------------------

/// GET /api/ab/rules?ab=&current=&pageSize=
pub async fn ab_rules_list(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    if q.get("ab").map(|s| s.is_empty()).unwrap_or(true) {
        return jerr("missing ab").into_response();
    }
    Json(json!({ "data": [], "total": 0 })).into_response()
}

pub async fn ab_rule_add(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    Json(json!({})).into_response()
}
pub async fn ab_rule_update(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    Json(json!({})).into_response()
}
pub async fn ab_rules_delete(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    Json(json!({})).into_response()
}

/// PUT /api/ab/password — batch set password for peers
pub async fn ab_peers_password(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    let v = parse_body(&body);
    let ab = sv(&v, "ab");
    let password = sv(&v, "password");
    if ab.is_empty() {
        return jerr("missing ab").into_response();
    }
    for id in list_of(&v, &["peers", "the_id", "rows", "ids", "guids"]) {
        let _ = sqlx::query("UPDATE ab_peers SET password = ?, updated_at = ? WHERE ab_guid = ? AND id = ?")
            .bind(&password).bind(now()).bind(&ab).bind(&id).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

/// PUT /api/ab/peers/note — batch set note
pub async fn ab_peers_note(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    let v = parse_body(&body);
    let ab = sv(&v, "ab");
    let note = sv(&v, "note");
    if ab.is_empty() {
        return jerr("missing ab").into_response();
    }
    for id in list_of(&v, &["peers", "the_id", "rows", "ids", "guids"]) {
        let _ = sqlx::query("UPDATE ab_peers SET note = ?, updated_at = ? WHERE ab_guid = ? AND id = ?")
            .bind(&note).bind(now()).bind(&ab).bind(&id).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

/// PUT /api/ab/peers/tag — batch add/remove tag
pub async fn ab_peers_tag(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    let v = parse_body(&body);
    let ab = sv(&v, "ab");
    let tag = sv(&v, "tag");
    let remove = crate::util::sb(&v, "remove") || sv(&v, "action") == "remove";
    if ab.is_empty() {
        return jerr("missing ab").into_response();
    }
    let ids = list_of(&v, &["peers", "the_id", "rows", "ids", "guids"]);
    for id in ids {
        let row = sqlx::query("SELECT tags FROM ab_peers WHERE ab_guid = ? AND id = ?")
            .bind(&ab).bind(&id).fetch_optional(&pool).await.ok().flatten();
        if let Some(r) = row {
            let tags: Vec<Value> = serde_json::from_str::<Value>(&r.get::<String, _>("tags"))
                .ok()
                .and_then(|x| x.as_array().cloned())
                .unwrap_or_default();
            let mut tags: Vec<String> = tags.into_iter().filter_map(|t| t.as_str().map(|s| s.to_string())).collect();
            if remove {
                tags.retain(|t| t != &tag);
            } else if !tag.is_empty() && !tags.contains(&tag) {
                tags.push(tag.clone());
            }
            let _ = sqlx::query("UPDATE ab_peers SET tags = ?, updated_at = ? WHERE ab_guid = ? AND id = ?")
                .bind(json!(tags).to_string()).bind(now()).bind(&ab).bind(&id).execute(&pool).await;
        }
    }
    Json(json!({})).into_response()
}

/// DELETE /api/ab/peer/guid/{ab} — delete peers by their guid list (same ids for us)
pub async fn ab_peers_delete_by_guid(State(pool): State<SqlitePool>, headers: HeaderMap, Path(ab): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    crate::api_ab::ab_peer_delete(State(pool), headers, Path(ab), body).await.map(|s| s.into_response()).unwrap_or_else(|e| e.into_response())
}

// recycle bin (mapped onto our ab_bin table: id, ab_guid, peer_id, data, deleted_at)
pub async fn ab_bin_restore_compat(State(pool): State<SqlitePool>, headers: HeaderMap, Path(ab): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    let v = parse_body(&body);
    for id in list_of(&v, &["rows", "ids", "guids", "peers"]) {
        let row = sqlx::query("SELECT id FROM ab_bin WHERE ab_guid = ? AND peer_id = ? ORDER BY id DESC LIMIT 1")
            .bind(&ab).bind(&id).fetch_optional(&pool).await.ok().flatten();
        if let Some(r) = row {
            let bid: i64 = r.get("id");
            let b = parse_body(&json!({ "id": bid }).to_string());
            // reuse admin restore by direct SQL
            let _ = b;
            let data = sqlx::query("SELECT data FROM ab_bin WHERE id = ?").bind(bid).fetch_optional(&pool).await.ok().flatten();
            if let Some(dr) = data {
                let d: Value = serde_json::from_str(&dr.get::<String, _>("data")).unwrap_or_else(|_| json!({}));
                let g = |k: &str| d.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
                let _ = sqlx::query(
                    "INSERT OR REPLACE INTO ab_peers (ab_guid, id, hash, password, alias, note, username, hostname, platform, tags, force_always_relay, rdp_port, rdp_username, login_name, device_group_name, updated_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(&ab).bind(g("id")).bind(g("hash")).bind(g("password")).bind(g("alias")).bind(g("note"))
                .bind(g("username")).bind(g("hostname")).bind(g("platform"))
                .bind(if g("tags").is_empty() { "[]".to_string() } else { g("tags") })
                .bind(g("force_always_relay")).bind(g("rdp_port")).bind(g("rdp_username")).bind(g("login_name")).bind(g("device_group_name"))
                .bind(now())
                .execute(&pool).await;
                let _ = sqlx::query("DELETE FROM ab_bin WHERE id = ?").bind(bid).execute(&pool).await;
            }
        }
    }
    Json(json!({})).into_response()
}

pub async fn ab_bin_delete_compat(State(pool): State<SqlitePool>, headers: HeaderMap, Path(ab): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    let v = parse_body(&body);
    for id in list_of(&v, &["rows", "ids", "guids", "peers"]) {
        let _ = sqlx::query("DELETE FROM ab_bin WHERE ab_guid = ? AND peer_id = ?").bind(&ab).bind(&id).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

pub async fn ab_bin_empty_compat(State(pool): State<SqlitePool>, headers: HeaderMap, Path(ab): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    let _ = sqlx::query("DELETE FROM ab_bin WHERE ab_guid = ?").bind(&ab).execute(&pool).await;
    Json(json!({})).into_response()
}

/// GET /api/ab/shared/profile/{ab}
pub async fn ab_shared_profile_get(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    let row = sqlx::query("SELECT * FROM ab_profiles WHERE guid = ?").bind(&guid).fetch_optional(&pool).await.ok().flatten();
    let Some(r) = row else { return jerr("Profile not found").into_response() };
    let owner_id: i64 = r.get("owner_id");
    let owner = crate::model::user_name_by_id(&pool, Some(owner_id)).await.unwrap_or_default();
    let info: Value = serde_json::from_str(&r.get::<String, _>("info")).unwrap_or_else(|_| json!({}));
    Json(json!({
        "guid": guid,
        "name": r.get::<String, _>("name"),
        "owner": owner,
        "note": r.get::<String, _>("note"),
        "info": info,
        "rule": r.get::<i64, _>("rule"),
    })).into_response()
}

/// POST /api/ab/shared/add {name, owner?, note?, info?, rule?}
pub async fn ab_shared_add(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    let me = match op_scope(&pool, &headers, "addressbooks").await { Ok(u) => u, Err(r) => return r };
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() {
        return jerr("Name is empty").into_response();
    }
    let owner = if let Some(id) = id_of(&v, "owner_id").or_else(|| id_of(&v, "owner")) {
        id
    } else {
        match sv(&v, "owner") {
            s if !s.is_empty() => user_by_name(&pool, &s).await.ok().flatten().map(|u| u.id).unwrap_or(me.id),
            _ => me.id,
        }
    };
    let guid = new_guid();
    let info = v.get("info").cloned().unwrap_or_else(|| json!({}));
    let rule = v.get("rule").and_then(|x| x.as_i64()).unwrap_or(1).clamp(1, 3);
    let _ = sqlx::query("INSERT INTO ab_profiles (guid, name, owner_id, note, info, rule, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(&guid).bind(&name).bind(owner).bind(sv(&v, "note")).bind(info.to_string()).bind(rule).bind(now())
        .execute(&pool).await;
    let _ = sqlx::query("INSERT OR IGNORE INTO ab_grants (guid, user_id, rule) VALUES (?, ?, 3)").bind(&guid).bind(owner).execute(&pool).await;
    Json(json!({ "guid": guid })).into_response()
}

/// PUT /api/ab/shared/update/profile {guid, name?, note?, info?, pwd?/password?}
pub async fn ab_shared_update(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    let v = parse_body(&body);
    let guid = sv(&v, "guid");
    if guid.is_empty() {
        return jerr("missing guid").into_response();
    }
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
        let _ = sqlx::query("UPDATE ab_profiles SET name = ? WHERE guid = ?").bind(name.trim()).bind(&guid).execute(&pool).await;
    }
    if let Some(note) = v.get("note").and_then(|x| x.as_str()) {
        let _ = sqlx::query("UPDATE ab_profiles SET note = ? WHERE guid = ?").bind(note).bind(&guid).execute(&pool).await;
    }
    if let Some(info) = v.get("info") {
        let _ = sqlx::query("UPDATE ab_profiles SET info = ? WHERE guid = ?").bind(info.to_string()).bind(&guid).execute(&pool).await;
    }
    if let Some(rule) = v.get("rule").and_then(|x| x.as_i64()) {
        let _ = sqlx::query("UPDATE ab_profiles SET rule = ? WHERE guid = ?").bind(rule.clamp(1, 3)).bind(&guid).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

/// DELETE /api/ab/shared — body array of guids
pub async fn ab_shared_delete(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "addressbooks").await { return r; }
    let v = parse_body(&body);
    let mut guids = list_of(&v, &["rows", "guids", "keys"]);
    if let Some(g) = v.get("guid").and_then(|x| x.as_str()) {
        guids.push(g.to_string());
    }
    for guid in guids {
        let _ = sqlx::query("DELETE FROM ab_profiles WHERE guid = ?").bind(&guid).execute(&pool).await;
        let _ = sqlx::query("DELETE FROM ab_grants WHERE guid = ?").bind(&guid).execute(&pool).await;
        let _ = sqlx::query("DELETE FROM ab_peers WHERE ab_guid = ?").bind(&guid).execute(&pool).await;
        let _ = sqlx::query("DELETE FROM ab_tags WHERE ab_guid = ?").bind(&guid).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

// ---------------------------------------------------------------------------
// custom clients (mapped onto our custom_clients table)
// ---------------------------------------------------------------------------

pub async fn custom_clients_list(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "clientgen").await { return r; }
    let rows = sqlx::query("SELECT * FROM custom_clients ORDER BY id DESC").fetch_all(&pool).await.unwrap_or_default();
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "guid": r.get::<i64, _>("id").to_string(),
                "name": r.get::<String, _>("name"),
                "app_name": r.get::<String, _>("name"),
                "note": "",
                "status": 1,
                "version": r.get::<i64, _>("version").to_string(),
            })
        })
        .collect();
    Json(json!({ "data": data, "total": data.len() })).into_response()
}

pub async fn custom_clients_version() -> Response {
    Json(json!("0.0.0")).into_response()
}

pub async fn custom_client_get(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "clientgen").await { return r; }
    let Ok(id) = guid.trim().parse::<i64>() else { return jerr("Custom client not found").into_response() };
    let row = sqlx::query("SELECT * FROM custom_clients WHERE id = ?").bind(id).fetch_optional(&pool).await.ok().flatten();
    let Some(r) = row else { return jerr("Custom client not found").into_response() };
    Json(json!({
        "guid": id.to_string(),
        "name": r.get::<String, _>("name"),
        "app_name": r.get::<String, _>("name"),
        "note": "",
        "status": 1,
        "version": r.get::<i64, _>("version").to_string(),
        "server": r.get::<String, _>("server"),
    })).into_response()
}

pub async fn custom_client_create(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "clientgen").await { return r; }
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() {
        return jerr("Name is empty").into_response();
    }
    let res = sqlx::query("INSERT INTO custom_clients (name, server, api_server, key, presets, version, created_at, updated_at) VALUES (?, ?, ?, ?, '{}', 1, ?, ?)")
        .bind(&name).bind(sv(&v, "server")).bind(sv(&v, "api_server")).bind(sv(&v, "key")).bind(now()).bind(now())
        .execute(&pool).await;
    match res {
        Ok(r) => Json(json!({ "guid": r.last_insert_rowid().to_string() })).into_response(),
        Err(_) => jerr("Custom client already exists").into_response(),
    }
}

pub async fn custom_client_update(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "clientgen").await { return r; }
    let Ok(id) = guid.trim().parse::<i64>() else { return jerr("Custom client not found").into_response() };
    let v = parse_body(&body);
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
        let _ = sqlx::query("UPDATE custom_clients SET name = ? WHERE id = ?").bind(name.trim()).bind(id).execute(&pool).await;
    }
    if let Some(s) = v.get("server").and_then(|x| x.as_str()) {
        let _ = sqlx::query("UPDATE custom_clients SET server = ? WHERE id = ?").bind(s).bind(id).execute(&pool).await;
    }
    let _ = sqlx::query("UPDATE custom_clients SET version = version + 1, updated_at = ? WHERE id = ?").bind(now()).bind(id).execute(&pool).await;
    Json(json!({})).into_response()
}

pub async fn custom_client_delete(State(pool): State<SqlitePool>, headers: HeaderMap, Path(guid): Path<String>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "clientgen").await { return r; }
    if let Ok(id) = guid.trim().parse::<i64>() {
        let _ = sqlx::query("DELETE FROM custom_clients WHERE id = ?").bind(id).execute(&pool).await;
    }
    Json(json!({})).into_response()
}

pub async fn custom_client_action(State(pool): State<SqlitePool>, headers: HeaderMap, Path((guid, action)): Path<(String, String)>) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "clientgen").await { return r; }
    log::info!("compat custom-client action: {guid}/{action}");
    Json(json!({ "status": "ok" })).into_response()
}

// ---------------------------------------------------------------------------
// TFA / verification (minimal)
// ---------------------------------------------------------------------------

/// POST /api/user/tfa/totp/enable {tfa_code?} — start TOTP setup. The official console
/// expects the otpauth:// URL as a plain JSON string. With `tfa_code` (Renew 2FA flow) the
/// current TOTP code must verify first.
pub async fn tfa_enable(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    let user = match op(&pool, &headers).await { Ok(u) => u, Err(r) => return r };
    let v = parse_body(&body);
    let code = {
        let c = sv(&v, "tfa_code");
        if c.is_empty() { sv(&v, "code") } else { c }
    };
    if !code.trim().is_empty() && !user.tfa_secret.is_empty() {
        let ok = crate::totp::from_base32(&user.tfa_secret)
            .map(|sec| crate::totp::verify(&sec, code.trim()))
            .unwrap_or(false);
        if !ok {
            return jerr("Can't verify the code").into_response();
        }
    }
    let secret = crate::totp::new_secret();
    let b32 = crate::totp::base32(&secret);
    let issuer = {
        let s = setting(&pool, "site_name").await.unwrap_or_default();
        if s.is_empty() { "RustDesk".to_string() } else { s }
    };
    let uri = crate::totp::otpauth_uri(&issuer, &user.name, &secret);
    let _ = set_setting(&pool, &format!("tfa_pending:{}", user.id), &b32).await;
    Json(json!(uri)).into_response()
}

/// POST /api/user/tfa/totp/verify {tfa_code|code} — activate TOTP. Official response:
/// `{"success": true, "backup_codes": [...]}` (or success:false on a wrong code).
pub async fn tfa_verify(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    let user = match op(&pool, &headers).await { Ok(u) => u, Err(r) => return r };
    let v = parse_body(&body);
    let code = {
        let c = sv(&v, "tfa_code");
        if c.is_empty() { sv(&v, "code") } else { c }
    };
    let pending = setting(&pool, &format!("tfa_pending:{}", user.id)).await.unwrap_or_default();
    if pending.is_empty() {
        return Json(json!({ "success": false })).into_response();
    }
    let ok = crate::totp::from_base32(&pending)
        .map(|sec| crate::totp::verify(&sec, code.trim()))
        .unwrap_or(false);
    if !ok {
        return Json(json!({ "success": false })).into_response();
    }
    let _ = sqlx::query("UPDATE users SET tfa_secret = ?, tfa_enabled = 1, updated_at = ? WHERE id = ?")
        .bind(&pending).bind(now()).bind(user.id).execute(&pool).await;
    let _ = set_setting(&pool, &format!("tfa_pending:{}", user.id), "").await;
    let codes = crate::auth::generate_backup_codes(&pool, user.id, 8).await.unwrap_or_default();
    Json(json!({ "success": true, "backup_codes": codes })).into_response()
}

/// PUT /api/user/tfa/totp/disable {code?}
pub async fn tfa_disable(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    let user = match op(&pool, &headers).await { Ok(u) => u, Err(r) => return r };
    let _ = sqlx::query("UPDATE users SET tfa_secret = '', tfa_enabled = 0, updated_at = ? WHERE id = ?")
        .bind(now()).bind(user.id).execute(&pool).await;
    Json(json!({})).into_response()
}

/// GET /api/user/tfa/totp/backup-codes?tfa_code=
pub async fn tfa_backup_codes(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let user = match op(&pool, &headers).await { Ok(u) => u, Err(r) => return r };
    let Some(code) = q.get("tfa_code").cloned() else {
        return (StatusCode::BAD_REQUEST, "Failed to deserialize query string: missing field `tfa_code`").into_response();
    };
    let Some(sec) = crate::totp::from_base32(&user.tfa_secret) else { return jerr("2FA is not enabled").into_response() };
    if !crate::totp::verify(&sec, &code) {
        return jerr("Wrong code").into_response();
    }
    match crate::auth::generate_backup_codes(&pool, user.id, 8).await {
        Ok(codes) => Json(json!(codes)).into_response(),
        Err(e) => e.into_response(),
    }
}

/// PUT /api/user/tfa/totp/enforce {guid, enforce?} — admin forces TFA for a user (we just track).
pub async fn tfa_enforce(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "users").await { return r; }
    let v = parse_body(&body);
    if let Some(uid) = id_of(&v, "guid").or_else(|| id_of(&v, "user_id")) {
        let _ = set_setting(&pool, &format!("tfa_enforce:{uid}"), if crate::util::sb(&v, "enforce") { "1" } else { "0" }).await;
    }
    Json(json!({})).into_response()
}

/// POST /api/user/tfa/totp/verify-user {name|username, tfa_code|code, secret?} — forced-TFA
/// enrolment from the login page. Unauthenticated by design -> rate limited per user like
/// the login second step (10 failed codes / 10 min). Official response: {success, backup_codes}.
pub async fn tfa_verify_user(State(pool): State<SqlitePool>, body: String) -> Response {
    let v = parse_body(&body);
    let username = {
        let n = sv(&v, "username");
        if n.is_empty() { sv(&v, "name") } else { n }
    };
    let code = {
        let c = sv(&v, "tfa_code");
        if c.is_empty() { sv(&v, "code") } else { c }
    };
    let Some(user) = user_by_name(&pool, username.trim()).await.ok().flatten() else {
        return jerr("User not exist").into_response();
    };
    let key = format!("code-user:{}", user.id);
    if !crate::util::rate_allowed(&key, 10, 600) {
        return (StatusCode::TOO_MANY_REQUESTS,
                Json(json!({ "error": "Too many failed attempts, please try again later" })))
            .into_response();
    }
    // Forced-TFA enrolment verifies against the pending secret from the login step;
    // otherwise fall back to the stored secret / backup codes.
    let pending = setting(&pool, &format!("tfa_pending:{}", user.id)).await.unwrap_or_default();
    let secret_b32 = if !pending.is_empty() { pending.clone() } else { user.tfa_secret.clone() };
    let code_ok = crate::totp::from_base32(&secret_b32)
        .map(|sec| crate::totp::verify(&sec, code.trim()))
        .unwrap_or(false)
        || crate::auth::verify_backup_code(&pool, user.id, &code).await;
    if !code_ok {
        crate::util::rate_fail(&key, 600);
        return Json(json!({ "success": false })).into_response();
    }
    crate::util::rate_clear(&key);
    if !pending.is_empty() {
        let _ = sqlx::query("UPDATE users SET tfa_secret = ?, tfa_enabled = 1, updated_at = ? WHERE id = ?")
            .bind(&pending).bind(now()).bind(user.id).execute(&pool).await;
        let _ = set_setting(&pool, &format!("tfa_pending:{}", user.id), "").await;
    }
    let codes = crate::auth::generate_backup_codes(&pool, user.id, 8).await.unwrap_or_default();
    Json(json!({ "success": true, "backup_codes": codes })).into_response()
}


/// PUT /api/user/disable_login_verification {guid?}
pub async fn disable_login_verification(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = op_scope(&pool, &headers, "users").await { return r; }
    let v = parse_body(&body);
    if let Some(uid) = id_of(&v, "guid").or_else(|| id_of(&v, "user_id")) {
        let _ = set_setting(&pool, &format!("login_verify_disabled:{uid}"), "1").await;
    }
    Json(json!({})).into_response()
}

/// POST /api/user/verification-code — send email verification code (accept; SMTP optional).
pub async fn user_verification_code(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    if let Err(r) = op(&pool, &headers).await { return r; }
    Json(json!({})).into_response()
}

/// POST /api/user/update-verify {type,user,secret}
pub async fn user_update_verify(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    if let Err(r) = op(&pool, &headers).await { return r; }
    Json(json!({})).into_response()
}

/// POST /api/verify/user / POST /api/verify/update — email verify links.
pub async fn verify_user(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    if let Err(r) = op(&pool, &headers).await { return r; }
    Json(json!({})).into_response()
}
pub async fn verify_update(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    if let Err(r) = op(&pool, &headers).await { return r; }
    Json(json!({})).into_response()
}

/// PUT /api/user/unsubscribe-email
pub async fn user_unsubscribe_email(State(pool): State<SqlitePool>, headers: HeaderMap, _body: String) -> Response {
    if let Err(r) = op(&pool, &headers).await { return r; }
    Json(json!({})).into_response()
}

/// PUT /api/user/reset-password — self reset request {email?} or {username?}
pub async fn user_reset_password(State(_pool): State<SqlitePool>, _body: String) -> Response {
    Json(json!({})).into_response()
}

/// POST /api/user/avatar {data_base64, mime_type}
pub async fn user_avatar_upload(State(pool): State<SqlitePool>, headers: HeaderMap, body: String) -> Response {
    let user = match op(&pool, &headers).await { Ok(u) => u, Err(r) => return r };
    let v = parse_body(&body);
    let b64 = sv(&v, "data_base64");
    let mime = sv(&v, "mime_type");
    if b64.is_empty() {
        return jerr("empty avatar").into_response();
    }
    use base64::Engine;
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64.as_bytes()) else {
        return jerr("invalid base64").into_response();
    };
    if bytes.len() > 512 * 1024 {
        return jerr("avatar too large").into_response();
    }
    let ext = match mime.as_str() {
        "image/png" => "png",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "jpg",
    };
    let dir = crate::util::records_dir().parent().unwrap_or_else(|| std::path::Path::new(".")).join("avatars");
    let _ = tokio::fs::create_dir_all(&dir).await;
    let name = format!("user-{}.{}", user.id, ext);
    if tokio::fs::write(dir.join(&name), &bytes).await.is_err() {
        return jerr("failed to save avatar").into_response();
    }
    let url = format!("/avatar/{name}");
    let _ = sqlx::query("UPDATE users SET avatar = ?, updated_at = ? WHERE id = ?")
        .bind(&url).bind(now()).bind(user.id).execute(&pool).await;
    Json(json!({ "avatar": url })).into_response()
}

pub async fn user_avatar_delete(State(pool): State<SqlitePool>, headers: HeaderMap) -> Response {
    let user = match op(&pool, &headers).await { Ok(u) => u, Err(r) => return r };
    let _ = sqlx::query("UPDATE users SET avatar = '', updated_at = ? WHERE id = ?")
        .bind(now()).bind(user.id).execute(&pool).await;
    Json(json!({})).into_response()
}

/// GET /avatar/{name}
pub async fn avatar_get(Path(name): Path<String>) -> Response {
    if !safe_rel_path(&name) || name.contains('/') {
        return StatusCode::NOT_FOUND.into_response();
    }
    let dir = crate::util::records_dir().parent().unwrap_or_else(|| std::path::Path::new(".")).join("avatars");
    let bytes = match tokio::fs::read(dir.join(&name)).await {
        Ok(b) => b,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    let ct = if name.ends_with(".png") {
        "image/png"
    } else if name.ends_with(".webp") {
        "image/webp"
    } else if name.ends_with(".gif") {
        "image/gif"
    } else {
        "image/jpeg"
    };
    ([(header::CONTENT_TYPE, ct)], bytes).into_response()
}

#[allow(dead_code)]
fn _keep_imports(pool: &SqlitePool) {
    let _ = (device_by_id(pool, ""), Device::default(), ApiError::bad("x"), Json(json!({})));
}

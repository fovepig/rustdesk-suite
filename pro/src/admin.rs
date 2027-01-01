//! Web-console admin API (/admin/api/*). All handlers require a logged-in admin user.
use crate::auth::{console_scopes, hash_password, require_scope};
use crate::model::{device_by_id, set_setting, setting, user_by_id, User};
use crate::util::{new_guid, now, page_bounds, parse_body, rand_token, sha256_hex, si, sv, ApiError, ApiResult};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

fn parse_json_obj(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| json!({}))
}

pub async fn overview(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "").await?;
    let t = now();
    let devices_total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices").fetch_one(&pool).await?;
    let devices_online: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices WHERE last_seen_at >= ?")
        .bind(t - 60)
        .fetch_one(&pool)
        .await?;
    let users_total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&pool).await?;
    let groups_total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM device_groups").fetch_one(&pool).await?;
    let strategies_total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM strategies").fetch_one(&pool).await?;
    let audits_total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audits").fetch_one(&pool).await?;
    let audits_today: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audits WHERE ts >= ? AND kind IN ('conn','file','alarm')")
        .bind(t - 86400)
        .fetch_one(&pool)
        .await?;
    let records_total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM records").fetch_one(&pool).await?;
    let ab_total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ab_profiles").fetch_one(&pool).await?;
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "site_name": setting(&pool, "site_name").await.unwrap_or_default(),
        "devices_total": devices_total,
        "devices_online": devices_online,
        "users_total": users_total,
        "groups_total": groups_total,
        "strategies_total": strategies_total,
        "audits_total": audits_total,
        "audits_today": audits_today,
        "records_total": records_total,
        "ab_profiles_total": ab_total,
        "notice": setting(&pool, "notice").await.unwrap_or_default(),
        "team_name": setting(&pool, "team_name").await.unwrap_or_default(),
        "team_contact": setting(&pool, "team_contact").await.unwrap_or_default(),
        "server_time": t,
    })))
}

// ---------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------

/// Pure formatter (names resolved by caller) — used by the batched list endpoint.
fn device_json_fields(d: &crate::model::Device, user_name: &str, gname: &str) -> Value {
    let conns: Value = serde_json::from_str(&d.online_conns).unwrap_or_else(|_| json!([]));
    json!({
        "id": d.id,
        "uuid": d.uuid,
        "pk": d.pk,
        "user_id": d.user_id,
        "user_name": user_name,
        "device_group_id": d.device_group_id,
        "device_group_name": gname,
        "strategy_id": d.strategy_id,
        "note": d.note,
        "username": d.username,
        "hostname": d.hostname,
        "os": d.os,
        "version": d.version,
        "cpu": d.cpu,
        "memory": d.memory,
        "info": parse_json_obj(&d.info),
        "deployed": d.deployed,
        "online": d.is_online(),
        "last_seen_at": d.last_seen_at,
        "online_conns": conns,
        "created_at": d.created_at,
        "updated_at": d.updated_at,
    })
}

async fn device_json(pool: &SqlitePool, r: &sqlx::sqlite::SqliteRow) -> Value {
    let d = match crate::model::Device::from_row(r) {
        Ok(d) => d,
        Err(_) => return Value::Null,
    };
    let user_name = crate::model::user_name_by_id(pool, d.user_id).await.unwrap_or_default();
    let gname = crate::model::group_name(pool, d.device_group_id).await.unwrap_or_default();
    device_json_fields(&d, &user_name, &gname)
}

pub async fn devices(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "devices").await?;
    let (_c, page_size, offset) = page_bounds(&q);
    let search = q.get("q").cloned().unwrap_or_default().trim().to_string();
    let like = format!("%{search}%");
    let (total, rows) = if search.is_empty() {
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices").fetch_one(&pool).await?;
        let rows = sqlx::query("SELECT * FROM devices ORDER BY last_seen_at DESC, id LIMIT ? OFFSET ?")
            .bind(page_size)
            .bind(offset)
            .fetch_all(&pool)
            .await?;
        (total, rows)
    } else {
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM devices WHERE id LIKE ? OR hostname LIKE ? OR username LIKE ? OR note LIKE ?",
        )
        .bind(&like)
        .bind(&like)
        .bind(&like)
        .bind(&like)
        .fetch_one(&pool)
        .await?;
        let rows = sqlx::query(
            "SELECT * FROM devices WHERE id LIKE ? OR hostname LIKE ? OR username LIKE ? OR note LIKE ? ORDER BY last_seen_at DESC, id LIMIT ? OFFSET ?",
        )
        .bind(&like)
        .bind(&like)
        .bind(&like)
        .bind(&like)
        .bind(page_size)
        .bind(offset)
        .fetch_all(&pool)
        .await?;
        (total, rows)
    };
    // Batch-load user/group names once instead of 2 queries per device row.
    let unames: std::collections::HashMap<i64, String> = sqlx::query("SELECT id, name FROM users")
        .fetch_all(&pool)
        .await?
        .iter()
        .map(|r| (r.get::<i64, _>("id"), r.get::<String, _>("name")))
        .collect();
    let gnames: std::collections::HashMap<i64, String> = sqlx::query("SELECT id, name FROM device_groups")
        .fetch_all(&pool)
        .await?
        .iter()
        .map(|r| (r.get::<i64, _>("id"), r.get::<String, _>("name")))
        .collect();
    let mut data = Vec::new();
    for r in rows {
        let d = match crate::model::Device::from_row(&r) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let un = d.user_id.and_then(|u| unames.get(&u)).cloned().unwrap_or_default();
        let gn = d.device_group_id.and_then(|g| gnames.get(&g)).cloned().unwrap_or_default();
        data.push(device_json_fields(&d, &un, &gn));
    }
    Ok(Json(json!({"total": total, "data": data})))
}

pub async fn device_get(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "devices").await?;
    let row = sqlx::query("SELECT * FROM devices WHERE id = ?")
        .bind(&id)
        .fetch_optional(&pool)
        .await?
        .ok_or_else(|| ApiError::not_found("device not found"))?;
    Ok(Json(device_json(&pool, &row).await))
}

pub async fn device_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "devices").await?;
    let v = parse_body(&body);
    let _ = device_by_id(&pool, &id).await?.ok_or_else(|| ApiError::not_found("device not found"))?;
    if let Some(note) = v.get("note").and_then(|x| x.as_str()) {
        sqlx::query("UPDATE devices SET note = ?, updated_at = ? WHERE id = ?")
            .bind(note)
            .bind(now())
            .bind(&id)
            .execute(&pool)
            .await?;
    }
    for (key, col) in [("user_id", "user_id"), ("device_group_id", "device_group_id"), ("strategy_id", "strategy_id")] {
        if let Some(field) = v.get(key) {
            let val: Option<i64> = match field {
                Value::Null => None,
                Value::Number(n) => n.as_i64().filter(|x| *x > 0),
                Value::String(s) => s.parse::<i64>().ok().filter(|x| *x > 0),
                _ => None,
            };
            sqlx::query(&format!("UPDATE devices SET {col} = ?, updated_at = ? WHERE id = ?"))
                .bind(val)
                .bind(now())
                .bind(&id)
                .execute(&pool)
                .await?;
        }
    }
    audit_admin(&pool, &admin_user, "device.update", json!({"id": id})).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn device_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "devices").await?;
    sqlx::query("DELETE FROM devices WHERE id = ?").bind(&id).execute(&pool).await?;
    audit_admin(&pool, &admin_user, "device.delete", json!({"id": id})).await;
    Ok(Json(json!({"ok": true})))
}

/// POST /admin/api/devices/{id}/action  {action: "disconnect" | "sysinfo" | "disconnect_conn", conn_id?}
pub async fn device_action(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "devices").await?;
    let v = parse_body(&body);
    let action = sv(&v, "action");
    let dev = device_by_id(&pool, &id).await?.ok_or_else(|| ApiError::not_found("device not found"))?;
    match action.as_str() {
        "disconnect" => {
            // Ask the device to drop every currently alive connection on the next heartbeat.
            let conns: Vec<i64> = serde_json::from_str(&dev.online_conns).unwrap_or_default();
            sqlx::query("UPDATE devices SET disconnect_conns = ? WHERE id = ?")
                .bind(serde_json::to_string(&conns).unwrap_or_else(|_| "[]".into()))
                .bind(&id)
                .execute(&pool)
                .await?;
            Ok(Json(json!({"ok": true, "queued": conns})))
        }
        "disconnect_conn" => {
            let cid = si(&v, "conn_id");
            let mut conns: Vec<i64> = serde_json::from_str(&dev.disconnect_conns).unwrap_or_default();
            conns.push(cid);
            sqlx::query("UPDATE devices SET disconnect_conns = ? WHERE id = ?")
                .bind(serde_json::to_string(&conns).unwrap_or_else(|_| "[]".into()))
                .bind(&id)
                .execute(&pool)
                .await?;
            Ok(Json(json!({"ok": true})))
        }
        "sysinfo" => {
            sqlx::query("UPDATE devices SET force_sysinfo = 1 WHERE id = ?").bind(&id).execute(&pool).await?;
            Ok(Json(json!({"ok": true})))
        }
        _ => Err(ApiError::bad("unknown action")),
    }
}

// ---------------------------------------------------------------------------
// Users
// ---------------------------------------------------------------------------

fn admin_user_json(u: &User, device_count: i64) -> Value {
    let mut v = u.payload();
    v["tfa_enabled"] = json!(u.tfa_enabled);
    v["strategy_id"] = json!(u.strategy_id);
    v["device_count"] = json!(device_count);
    v
}

pub async fn users(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "users").await?;
    let (_c, page_size, offset) = page_bounds(&q);
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&pool).await?;
    let rows = sqlx::query("SELECT * FROM users ORDER BY id LIMIT ? OFFSET ?")
        .bind(page_size)
        .bind(offset)
        .fetch_all(&pool)
        .await?;
    // One grouped count query instead of one COUNT(*) per user row.
    let counts: std::collections::HashMap<i64, i64> = sqlx::query(
        "SELECT user_id, COUNT(*) AS c FROM devices WHERE user_id IS NOT NULL GROUP BY user_id",
    )
    .fetch_all(&pool)
    .await?
    .iter()
    .map(|r| (r.get::<i64, _>("user_id"), r.get::<i64, _>("c")))
    .collect();
    let mut data = Vec::new();
    for r in rows {
        if let Ok(u) = User::from_row(&r) {
            data.push(admin_user_json(&u, *counts.get(&u.id).unwrap_or(&0)));
        }
    }
    Ok(Json(json!({"total": total, "data": data})))
}

pub async fn user_create(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "users").await?;
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() || name.len() > 64 || name.contains(' ') {
        return Err(ApiError::bad("invalid user name"));
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM users WHERE name = ? COLLATE NOCASE")
        .bind(&name)
        .fetch_optional(&pool)
        .await?;
    if exists.is_some() {
        return Err(ApiError::bad("User already exists"));
    }
    let password = {
        let p = sv(&v, "password");
        if p.is_empty() { rand_token(6) } else { p }
    };
    let hash = hash_password(&password).await?;
    let t = now();
    let strategy_id: Option<i64> = v.get("strategy_id").and_then(|x| x.as_i64()).filter(|x| *x > 0);
    let admin_role_id: Option<i64> = v.get("admin_role_id").and_then(|x| x.as_i64()).filter(|x| *x > 0);
    let control_role_id: Option<i64> = v.get("control_role_id").and_then(|x| x.as_i64()).filter(|x| *x > 0);
    let res = sqlx::query(
        "INSERT INTO users (name, display_name, email, password_hash, note, status, is_admin, strategy_id, admin_role_id, control_role_id, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(if sv(&v, "display_name").is_empty() { name.clone() } else { sv(&v, "display_name") })
    .bind(sv(&v, "email"))
    .bind(&hash)
    .bind(sv(&v, "note"))
    .bind(if v.get("status").is_some() { si(&v, "status") } else { 1 })
    .bind(if crate::util::sb(&v, "is_admin") { 1i64 } else { 0i64 })
    .bind(strategy_id)
    .bind(admin_role_id)
    .bind(control_role_id)
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await?;
    let new_id = res.last_insert_rowid();
    let mut out = json!({"ok": true, "id": new_id});
    if sv(&v, "password").is_empty() {
        out["generated_password"] = json!(password);
    }
    // NEW_USER_ENFORCE_TFA: new accounts get a TOTP secret right away (show it once to the admin).
    if crate::model::setting_bool(&pool, "new_user_enforce_tfa", false).await {
        let secret = crate::totp::new_secret();
        let b32 = crate::totp::base32(&secret);
        let issuer = {
            let sn = setting(&pool, "site_name").await.unwrap_or_default();
            if sn.is_empty() { "RustDesk".to_string() } else { sn }
        };
        sqlx::query("UPDATE users SET tfa_secret = ?, tfa_enabled = 1 WHERE id = ?")
            .bind(&b32)
            .bind(new_id)
            .execute(&pool)
            .await?;
        out["tfa_secret"] = json!(b32);
        out["tfa_otpauth"] = json!(crate::totp::otpauth_uri(&issuer, &name, &secret));
    }
    audit_admin(&pool, &admin_user, "user.create", json!({"user": name, "id": new_id})).await;
    Ok(Json(out))
}

pub async fn user_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "users").await?;
    let v = parse_body(&body);
    let _ = user_by_id(&pool, id).await?.ok_or_else(|| ApiError::not_found("user not found"))?;
    for (key, col) in [
        ("display_name", "display_name"),
        ("email", "email"),
        ("note", "note"),
        ("avatar", "avatar"),
        ("third_auth_type", "third_auth_type"),
    ] {
        if let Some(val) = v.get(key).and_then(|x| x.as_str()) {
            sqlx::query(&format!("UPDATE users SET {col} = ?, updated_at = ? WHERE id = ?"))
                .bind(val)
                .bind(now())
                .bind(id)
                .execute(&pool)
                .await?;
        }
    }
    if v.get("status").is_some() {
        sqlx::query("UPDATE users SET status = ?, updated_at = ? WHERE id = ?")
            .bind(si(&v, "status"))
            .bind(now())
            .bind(id)
            .execute(&pool)
            .await?;
    }
    if v.get("is_admin").is_some() {
        sqlx::query("UPDATE users SET is_admin = ?, updated_at = ? WHERE id = ?")
            .bind(if crate::util::sb(&v, "is_admin") { 1i64 } else { 0i64 })
            .bind(now())
            .bind(id)
            .execute(&pool)
            .await?;
    }
    if let Some(s) = v.get("strategy_id") {
        let sid: Option<i64> = s.as_i64().filter(|x| *x > 0);
        sqlx::query("UPDATE users SET strategy_id = ?, updated_at = ? WHERE id = ?")
            .bind(sid)
            .bind(now())
            .bind(id)
            .execute(&pool)
            .await?;
    }
    for (key, col) in [("admin_role_id", "admin_role_id"), ("control_role_id", "control_role_id")] {
        if let Some(s) = v.get(key) {
            let rid: Option<i64> = s.as_i64().filter(|x| *x > 0);
            sqlx::query(&format!("UPDATE users SET {col} = ?, updated_at = ? WHERE id = ?"))
                .bind(rid)
                .bind(now())
                .bind(id)
                .execute(&pool)
                .await?;
        }
    }
    audit_admin(&pool, &admin_user, "user.update", json!({"id": id})).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn user_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let admin = require_scope(&pool, &headers, "users").await?;
    if admin.id == id {
        return Err(ApiError::bad("Cannot delete yourself"));
    }
    let target = user_by_id(&pool, id).await?.ok_or_else(|| ApiError::not_found("user not found"))?;
    if target.is_admin {
        let admins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE is_admin = 1").fetch_one(&pool).await?;
        if admins <= 1 {
            return Err(ApiError::bad("Cannot delete the last admin"));
        }
    }
    sqlx::query("DELETE FROM users WHERE id = ?").bind(id).execute(&pool).await?;
    sqlx::query("DELETE FROM auth_tokens WHERE user_id = ?").bind(id).execute(&pool).await?;
    sqlx::query("UPDATE devices SET user_id = NULL WHERE user_id = ?").bind(id).execute(&pool).await?;
    sqlx::query("DELETE FROM ab_grants WHERE user_id = ?").bind(id).execute(&pool).await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn user_password(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "users").await?;
    let v = parse_body(&body);
    let password = sv(&v, "password");
    if password.len() < 4 {
        return Err(ApiError::bad("password too short"));
    }
    let hash = hash_password(&password).await?;
    sqlx::query("UPDATE users SET password_hash = ?, updated_at = ? WHERE id = ?")
        .bind(&hash)
        .bind(now())
        .bind(id)
        .execute(&pool)
        .await?;
    // Invalidate existing sessions of that user.
    sqlx::query("DELETE FROM auth_tokens WHERE user_id = ?").bind(id).execute(&pool).await?;
    Ok(Json(json!({"ok": true})))
}

/// POST /admin/api/users/{id}/tfa {enable: bool}
pub async fn user_tfa(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin = require_scope(&pool, &headers, "users").await?;
    let v = parse_body(&body);
    if sv(&v, "action") == "backup_codes" {
        let _ = user_by_id(&pool, id).await?.ok_or_else(|| ApiError::not_found("user not found"))?;
        let codes = crate::auth::generate_backup_codes(&pool, id, 8).await?;
        audit_admin(&pool, &admin, "user.tfa_backup_codes", json!({"user_id": id})).await;
        return Ok(Json(json!({"ok": true, "codes": codes})));
    }
    let enable = crate::util::sb(&v, "enable");
    let user = user_by_id(&pool, id).await?.ok_or_else(|| ApiError::not_found("user not found"))?;
    if enable {
        let secret = crate::totp::new_secret();
        let b32 = crate::totp::base32(&secret);
        let issuer = {
            let s = setting(&pool, "site_name").await.unwrap_or_default();
            if s.is_empty() { "RustDesk".to_string() } else { s }
        };
        let uri = crate::totp::otpauth_uri(&issuer, &user.name, &secret);
        sqlx::query("UPDATE users SET tfa_secret = ?, tfa_enabled = 1, updated_at = ? WHERE id = ?")
            .bind(&b32)
            .bind(now())
            .bind(id)
            .execute(&pool)
            .await?;
        Ok(Json(json!({"ok": true, "enabled": true, "secret": b32, "otpauth": uri})))
    } else {
        sqlx::query("UPDATE users SET tfa_secret = '', tfa_enabled = 0, updated_at = ? WHERE id = ?")
            .bind(now())
            .bind(id)
            .execute(&pool)
            .await?;
        Ok(Json(json!({"ok": true, "enabled": false})))
    }
}

// ---------------------------------------------------------------------------
// Device groups
// ---------------------------------------------------------------------------

pub async fn groups(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "groups").await?;
    let rows = sqlx::query(
        "SELECT g.*, (SELECT COUNT(*) FROM devices d WHERE d.device_group_id = g.id) AS device_count, \
         COALESCE((SELECT name FROM strategies s WHERE s.id = g.strategy_id), '') AS strategy_name \
         FROM device_groups g ORDER BY g.id",
    )
    .fetch_all(&pool)
    .await?;
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<i64, _>("id"),
                "name": r.get::<String, _>("name"),
                "note": r.get::<String, _>("note"),
                "strategy_id": r.get::<Option<i64>, _>("strategy_id"),
                "strategy_name": r.get::<String, _>("strategy_name"),
                "device_count": r.get::<i64, _>("device_count"),
                "created_at": r.get::<i64, _>("created_at"),
            })
        })
        .collect();
    Ok(Json(json!(data)))
}

pub async fn group_create(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "groups").await?;
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() {
        return Err(ApiError::bad("group name is empty"));
    }
    let strategy_id: Option<i64> = v.get("strategy_id").and_then(|x| x.as_i64()).filter(|x| *x > 0);
    let res = sqlx::query("INSERT INTO device_groups (name, note, strategy_id, created_at) VALUES (?, ?, ?, ?)")
        .bind(&name)
        .bind(sv(&v, "note"))
        .bind(strategy_id)
        .bind(now())
        .execute(&pool)
        .await
        .map_err(|e| {
            if e.to_string().contains("UNIQUE") {
                ApiError::bad("group name already exists")
            } else {
                ApiError::from(e)
            }
        })?;
    Ok(Json(json!({"ok": true, "id": res.last_insert_rowid()})))
}

pub async fn group_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "groups").await?;
    let v = parse_body(&body);
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
        sqlx::query("UPDATE device_groups SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id)
            .execute(&pool)
            .await?;
    }
    if let Some(note) = v.get("note").and_then(|x| x.as_str()) {
        sqlx::query("UPDATE device_groups SET note = ? WHERE id = ?")
            .bind(note)
            .bind(id)
            .execute(&pool)
            .await?;
    }
    if let Some(s) = v.get("strategy_id") {
        let sid: Option<i64> = s.as_i64().filter(|x| *x > 0);
        sqlx::query("UPDATE device_groups SET strategy_id = ? WHERE id = ?")
            .bind(sid)
            .bind(id)
            .execute(&pool)
            .await?;
    }
    audit_admin(&pool, &admin_user, "group.update", json!({"id": id})).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn group_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "groups").await?;
    sqlx::query("UPDATE devices SET device_group_id = NULL WHERE device_group_id = ?")
        .bind(id)
        .execute(&pool)
        .await?;
    sqlx::query("DELETE FROM device_groups WHERE id = ?").bind(id).execute(&pool).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Strategies
// ---------------------------------------------------------------------------

pub async fn strategies(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "strategies").await?;
    let rows = sqlx::query("SELECT * FROM strategies ORDER BY id").fetch_all(&pool).await?;
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<i64, _>("id"),
                "name": r.get::<String, _>("name"),
                "config_options": parse_json_obj(&r.get::<String, _>("config_options")),
                "extra": parse_json_obj(&r.get::<String, _>("extra")),
                "updated_at": r.get::<i64, _>("updated_at"),
            })
        })
        .collect();
    Ok(Json(json!(data)))
}

pub async fn strategy_create(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "strategies").await?;
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() {
        return Err(ApiError::bad("strategy name is empty"));
    }
    let cfg = v.get("config_options").cloned().unwrap_or_else(|| json!({}));
    let extra = v.get("extra").cloned().unwrap_or_else(|| json!({}));
    let res = sqlx::query("INSERT INTO strategies (name, config_options, extra, updated_at) VALUES (?, ?, ?, ?)")
        .bind(&name)
        .bind(cfg.to_string())
        .bind(extra.to_string())
        .bind(now())
        .execute(&pool)
        .await
        .map_err(|e| {
            if e.to_string().contains("UNIQUE") {
                ApiError::bad("strategy name already exists")
            } else {
                ApiError::from(e)
            }
        })?;
    Ok(Json(json!({"ok": true, "id": res.last_insert_rowid()})))
}

pub async fn strategy_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "strategies").await?;
    let v = parse_body(&body);
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
        sqlx::query("UPDATE strategies SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id)
            .execute(&pool)
            .await?;
    }
    if let Some(cfg) = v.get("config_options") {
        sqlx::query("UPDATE strategies SET config_options = ? WHERE id = ?")
            .bind(cfg.to_string())
            .bind(id)
            .execute(&pool)
            .await?;
    }
    if let Some(extra) = v.get("extra") {
        sqlx::query("UPDATE strategies SET extra = ? WHERE id = ?")
            .bind(extra.to_string())
            .bind(id)
            .execute(&pool)
            .await?;
    }
    sqlx::query("UPDATE strategies SET updated_at = ? WHERE id = ?")
        .bind(now())
        .bind(id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn strategy_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "strategies").await?;
    sqlx::query("UPDATE users SET strategy_id = NULL WHERE strategy_id = ?").bind(id).execute(&pool).await?;
    sqlx::query("UPDATE devices SET strategy_id = NULL WHERE strategy_id = ?").bind(id).execute(&pool).await?;
    sqlx::query("UPDATE device_groups SET strategy_id = NULL WHERE strategy_id = ?").bind(id).execute(&pool).await?;
    sqlx::query("DELETE FROM strategies WHERE id = ?").bind(id).execute(&pool).await?;
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Shared address-book profiles (admin management)
// ---------------------------------------------------------------------------

pub async fn ab_profiles(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "addressbooks").await?;
    let rows = sqlx::query("SELECT * FROM ab_profiles ORDER BY created_at").fetch_all(&pool).await?;
    let mut data = Vec::new();
    for r in rows {
        let guid: String = r.get("guid");
        let owner_id: i64 = r.get("owner_id");
        let owner = crate::model::user_name_by_id(&pool, Some(owner_id)).await.unwrap_or_default();
        let peers_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ab_peers WHERE ab_guid = ?")
            .bind(&guid)
            .fetch_one(&pool)
            .await?;
        let grants = sqlx::query(
            "SELECT g.user_id, g.rule, COALESCE(u.name, '') AS user_name FROM ab_grants g LEFT JOIN users u ON u.id = g.user_id WHERE g.guid = ?",
        )
        .bind(&guid)
        .fetch_all(&pool)
        .await?;
        let grants_json: Vec<Value> = grants
            .iter()
            .map(|g| json!({"user_id": g.get::<i64, _>("user_id"), "rule": g.get::<i64, _>("rule"), "user_name": g.get::<String, _>("user_name")}))
            .collect();
        data.push(json!({
            "guid": guid,
            "name": r.get::<String, _>("name"),
            "owner_id": owner_id,
            "owner": owner,
            "note": r.get::<String, _>("note"),
            "info": parse_json_obj(&r.get::<String, _>("info")),
            "rule": r.get::<i64, _>("rule"),
            "peers_count": peers_count,
            "grants": grants_json,
            "created_at": r.get::<i64, _>("created_at"),
        }));
    }
    Ok(Json(json!(data)))
}

pub async fn ab_profile_create(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "addressbooks").await?;
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() {
        return Err(ApiError::bad("name is empty"));
    }
    let guid = new_guid();
    let owner_id = si(&v, "owner_id");
    let info = v.get("info").cloned().unwrap_or_else(|| json!({}));
    sqlx::query("INSERT INTO ab_profiles (guid, name, owner_id, note, info, rule, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)")
        .bind(&guid)
        .bind(&name)
        .bind(owner_id)
        .bind(sv(&v, "note"))
        .bind(info.to_string())
        .bind(if v.get("rule").is_some() { si(&v, "rule").clamp(1, 3) } else { 1 })
        .bind(now())
        .execute(&pool)
        .await?;
    Ok(Json(json!({"ok": true, "guid": guid})))
}

pub async fn ab_profile_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "addressbooks").await?;
    let v = parse_body(&body);
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
        sqlx::query("UPDATE ab_profiles SET name = ? WHERE guid = ?").bind(name).bind(&guid).execute(&pool).await?;
    }
    if let Some(note) = v.get("note").and_then(|x| x.as_str()) {
        sqlx::query("UPDATE ab_profiles SET note = ? WHERE guid = ?").bind(note).bind(&guid).execute(&pool).await?;
    }
    if let Some(info) = v.get("info") {
        sqlx::query("UPDATE ab_profiles SET info = ? WHERE guid = ?").bind(info.to_string()).bind(&guid).execute(&pool).await?;
    }
    if v.get("rule").is_some() {
        sqlx::query("UPDATE ab_profiles SET rule = ? WHERE guid = ?")
            .bind(si(&v, "rule").clamp(1, 3))
            .bind(&guid)
            .execute(&pool)
            .await?;
    }
    if v.get("owner_id").is_some() {
        sqlx::query("UPDATE ab_profiles SET owner_id = ? WHERE guid = ?")
            .bind(si(&v, "owner_id"))
            .bind(&guid)
            .execute(&pool)
            .await?;
    }
    audit_admin(&pool, &admin_user, "ab_profile.update", json!({"guid": guid})).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn ab_profile_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "addressbooks").await?;
    sqlx::query("DELETE FROM ab_profiles WHERE guid = ?").bind(&guid).execute(&pool).await?;
    sqlx::query("DELETE FROM ab_grants WHERE guid = ?").bind(&guid).execute(&pool).await?;
    sqlx::query("DELETE FROM ab_peers WHERE ab_guid = ?").bind(&guid).execute(&pool).await?;
    sqlx::query("DELETE FROM ab_tags WHERE ab_guid = ?").bind(&guid).execute(&pool).await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn ab_grant_add(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "addressbooks").await?;
    let v = parse_body(&body);
    let user_id = si(&v, "user_id");
    let rule = si(&v, "rule").clamp(1, 3);
    if user_id <= 0 {
        return Err(ApiError::bad("user_id required"));
    }
    sqlx::query("INSERT INTO ab_grants (guid, user_id, rule) VALUES (?, ?, ?) ON CONFLICT(guid, user_id) DO UPDATE SET rule = excluded.rule")
        .bind(&guid)
        .bind(user_id)
        .bind(rule)
        .execute(&pool)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn ab_grant_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path((guid, user_id)): Path<(String, i64)>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "addressbooks").await?;
    sqlx::query("DELETE FROM ab_grants WHERE guid = ? AND user_id = ?")
        .bind(&guid)
        .bind(user_id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Audits
// ---------------------------------------------------------------------------

pub async fn audits(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "audits").await?;
    let (_c, page_size, offset) = page_bounds(&q);
    let kind = q.get("kind").cloned().unwrap_or_default();
    let search = q.get("q").cloned().unwrap_or_default().trim().to_string();
    let like = format!("%{search}%");
    let mut sql_count = String::from("SELECT COUNT(*) FROM audits WHERE 1=1");
    let mut sql_rows = String::from("SELECT * FROM audits WHERE 1=1");
    if !kind.is_empty() {
        sql_count.push_str(" AND kind = ?");
        sql_rows.push_str(" AND kind = ?");
    }
    if !search.is_empty() {
        sql_count.push_str(" AND (device_id LIKE ? OR peer_id LIKE ? OR peer_name LIKE ? OR ip LIKE ? OR note LIKE ?)");
        sql_rows.push_str(" AND (device_id LIKE ? OR peer_id LIKE ? OR peer_name LIKE ? OR ip LIKE ? OR note LIKE ?)");
    }
    sql_rows.push_str(" ORDER BY id DESC LIMIT ? OFFSET ?");
    let mut qc = sqlx::query_scalar::<_, i64>(&sql_count);
    let mut qr = sqlx::query(&sql_rows);
    if !kind.is_empty() {
        qc = qc.bind(&kind);
        qr = qr.bind(&kind);
    }
    if !search.is_empty() {
        for _ in 0..5 {
            qc = qc.bind(&like);
            qr = qr.bind(&like);
        }
    }
    let total = qc.fetch_one(&pool).await?;
    let rows = qr.bind(page_size).bind(offset).fetch_all(&pool).await?;
    let data: Vec<Value> = rows.iter().map(crate::api_audit::audit_row_json).collect();
    Ok(Json(json!({"total": total, "data": data})))
}

// ---------------------------------------------------------------------------
// Records
// ---------------------------------------------------------------------------

pub async fn records(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "records").await?;
    let rows = sqlx::query("SELECT id, name, size, created_at, updated_at, (head IS NOT NULL) AS has_head FROM records ORDER BY updated_at DESC")
        .fetch_all(&pool)
        .await?;
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<i64, _>("id"),
                "name": r.get::<String, _>("name"),
                "size": r.get::<i64, _>("size"),
                "created_at": r.get::<i64, _>("created_at"),
                "updated_at": r.get::<i64, _>("updated_at"),
                "has_head": r.get::<i64, _>("has_head") != 0,
            })
        })
        .collect();
    Ok(Json(json!(data)))
}

pub async fn record_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "records").await?;
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM records WHERE id = ?")
        .bind(id)
        .fetch_optional(&pool)
        .await?;
    if let Some(name) = name {
        let _ = tokio::fs::remove_file(crate::util::records_dir().join(&name)).await;
        sqlx::query("DELETE FROM records WHERE id = ?").bind(id).execute(&pool).await?;
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn record_download(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    require_scope(&pool, &headers, "records").await?;
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM records WHERE id = ?")
        .bind(id)
        .fetch_optional(&pool)
        .await?;
    let name = name.ok_or_else(|| ApiError::not_found("record not found"))?;
    let path = crate::util::records_dir().join(&name);
    let bytes = tokio::fs::read(&path).await.map_err(|_| ApiError::not_found("record file missing"))?;
    let mut resp = bytes.into_response();
    resp.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        format!("attachment; filename=\"{}\"", name.replace('"', "")).parse().unwrap_or_else(|_| header::HeaderValue::from_static("attachment")),
    );
    Ok(resp)
}

// ---------------------------------------------------------------------------
// Settings / OIDC providers / API tokens / client generator
// ---------------------------------------------------------------------------

pub async fn settings_get(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "settings").await?;
    let ldap = crate::ldap::sanitize(&crate::model::json_setting(&pool, "ldap").await);
    let smtp = crate::smtp::sanitize(crate::model::json_setting(&pool, "smtp").await);
    Ok(Json(json!({
        "site_name": setting(&pool, "site_name").await.unwrap_or_default(),
        "api_base_url": setting(&pool, "api_base_url").await.unwrap_or_default(),
        "max_peer_one_ab": setting(&pool, "max_peer_one_ab").await.unwrap_or_default(),
        "session_expire_hours": setting(&pool, "session_expire_hours").await.unwrap_or_default(),
        "audit_retention_days": setting(&pool, "audit_retention_days").await.unwrap_or_default(),
        "internal_secret": setting(&pool, "internal_secret").await.unwrap_or_default(),
        "deployment_required": crate::model::setting_bool(&pool, "deployment_required", false).await,
        "disable_new_device": crate::model::setting_bool(&pool, "disable_new_device", false).await,
        "access_require_login": crate::model::setting_bool(&pool, "access_require_login", false).await,
        "only_admin_access_unassigned": crate::model::setting_bool(&pool, "only_admin_access_unassigned", false).await,
        "id_change_support": crate::model::setting_bool(&pool, "id_change_support", true).await,
        "new_user_enforce_tfa": crate::model::setting_bool(&pool, "new_user_enforce_tfa", false).await,
        "email_tfa_enabled": crate::model::setting_bool(&pool, "email_tfa_enabled", false).await,
        "only_admin_access_logs": crate::model::setting_bool(&pool, "only_admin_access_logs", false).await,
        "disable_read_accessible": crate::model::setting_bool(&pool, "disable_read_accessible", false).await,
        "hbbs_public_key": setting(&pool, "hbbs_public_key").await.unwrap_or_default(),
        "notice": setting(&pool, "notice").await.unwrap_or_default(),
        "record_quota_mb": setting(&pool, "record_quota_mb").await.unwrap_or_default(),
        "allow_non_admin_see_other_group": crate::model::setting_bool(&pool, "allow_non_admin_see_other_group", false).await,
        "team_name": setting(&pool, "team_name").await.unwrap_or_default(),
        "team_contact": setting(&pool, "team_contact").await.unwrap_or_default(),
        "team_note": setting(&pool, "team_note").await.unwrap_or_default(),
        "relay_rules": crate::model::json_setting(&pool, "relay_rules").await,
        "geo_rules": crate::model::json_setting(&pool, "geo_rules").await,
        "geoip_proxy": setting(&pool, "geoip_proxy").await.unwrap_or_default(),
        "geoip_url": setting(&pool, "geoip_url").await.unwrap_or_default(),
        "ldap": ldap,
        "smtp": smtp,
    })))
}

pub async fn settings_put(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "settings").await?;
    let v = parse_body(&body);
    for key in [
        "site_name", "api_base_url", "max_peer_one_ab", "session_expire_hours", "audit_retention_days",
        "internal_secret", "hbbs_public_key", "notice", "team_name", "team_contact", "team_note",
        "geoip_proxy", "geoip_url", "record_quota_mb",
    ] {
        if let Some(val) = v.get(key) {
            let s = match val {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            set_setting(&pool, key, &s).await?;
        }
    }
    for key in [
        "deployment_required", "disable_new_device", "access_require_login",
        "only_admin_access_unassigned", "id_change_support", "new_user_enforce_tfa",
        "email_tfa_enabled", "only_admin_access_logs", "disable_read_accessible",
        "allow_non_admin_see_other_group",
    ] {
        if let Some(val) = v.get(key) {
            let on = match val {
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
                Value::String(s) => matches!(s.as_str(), "1" | "true" | "Y" | "y" | "on"),
                _ => false,
            };
            set_setting(&pool, key, if on { "1" } else { "0" }).await?;
        }
    }
    if let Some(smtp) = v.get("smtp") {
        // Preserve the stored password when the masked value is sent back.
        let mut obj = smtp.clone();
        if obj.get("password").and_then(|x| x.as_str()) == Some("********") {
            let old = crate::model::json_setting(&pool, "smtp").await;
            if let Some(oldpw) = old.get("password").and_then(|x| x.as_str()) {
                obj["password"] = json!(oldpw);
            }
        }
        set_setting(&pool, "smtp", &obj.to_string()).await?;
    }
    if let Some(ldap) = v.get("ldap") {
        // Preserve the stored password when the masked value is sent back.
        let old = crate::ldap::config(&pool).await;
        let mut obj = ldap.clone();
        if obj.get("bind_password").and_then(|x| x.as_str()) == Some("********") && !old.bind_password.is_empty() {
            obj["bind_password"] = json!(old.bind_password);
        }
        set_setting(&pool, "ldap", &obj.to_string()).await?;
    }
    if let Some(rules) = v.get("relay_rules") {
        let parsed = match rules {
            Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!([])),
            other => other.clone(),
        };
        if !parsed.is_array() {
            return Err(ApiError::bad("relay_rules must be an array of {cidr, relay}"));
        }
        set_setting(&pool, "relay_rules", &parsed.to_string()).await?;
    }
    if let Some(geo) = v.get("geo_rules") {
        let parsed = match geo {
            Value::Null => json!({}),
            Value::String(s) => {
                if s.trim().is_empty() {
                    json!({})
                } else {
                    serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({}))
                }
            }
            other => other.clone(),
        };
        if !parsed.is_object() {
            return Err(ApiError::bad("geo_rules must be an object {\"CN\": \"relay:port\", \"default\": ...}"));
        }
        set_setting(&pool, "geo_rules", &parsed.to_string()).await?;
    }
    audit_admin(&pool, &admin_user, "settings.update", json!({"keys": v.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>()).unwrap_or_default()})).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn oidc_list(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "settings").await?;
    let rows = sqlx::query("SELECT * FROM oidc_providers ORDER BY id").fetch_all(&pool).await?;
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            let secret: String = r.get("client_secret");
            json!({
                "id": r.get::<i64, _>("id"),
                "name": r.get::<String, _>("name"),
                "issuer": r.get::<String, _>("issuer"),
                "client_id": r.get::<String, _>("client_id"),
                "client_secret": if secret.is_empty() { String::new() } else { "********".to_string() },
                "scopes": r.get::<String, _>("scopes"),
                "enabled": r.get::<i64, _>("enabled") != 0,
            })
        })
        .collect();
    Ok(Json(json!(data)))
}

pub async fn oidc_create(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "settings").await?;
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    let issuer = sv(&v, "issuer").trim().to_string();
    if name.is_empty() || issuer.is_empty() {
        return Err(ApiError::bad("name and issuer are required"));
    }
    let scopes = {
        let s = sv(&v, "scopes");
        if s.is_empty() { "openid profile email".to_string() } else { s }
    };
    let res = sqlx::query(
        "INSERT INTO oidc_providers (name, issuer, client_id, client_secret, scopes, enabled) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(&issuer)
    .bind(sv(&v, "client_id"))
    .bind(sv(&v, "client_secret"))
    .bind(&scopes)
    .bind(if v.get("enabled").is_some() { if crate::util::sb(&v, "enabled") { 1i64 } else { 0i64 } } else { 1 })
    .execute(&pool)
    .await
    .map_err(|e| {
        if e.to_string().contains("UNIQUE") {
            ApiError::bad("provider name already exists")
        } else {
            ApiError::from(e)
        }
    })?;
    Ok(Json(json!({"ok": true, "id": res.last_insert_rowid()})))
}

pub async fn oidc_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "settings").await?;
    let v = parse_body(&body);
    for (key, col) in [("name", "name"), ("issuer", "issuer"), ("client_id", "client_id"), ("scopes", "scopes")] {
        if let Some(val) = v.get(key).and_then(|x| x.as_str()) {
            sqlx::query(&format!("UPDATE oidc_providers SET {col} = ? WHERE id = ?"))
                .bind(val)
                .bind(id)
                .execute(&pool)
                .await?;
        }
    }
    if let Some(secret) = v.get("client_secret").and_then(|x| x.as_str()) {
        if secret != "********" {
            sqlx::query("UPDATE oidc_providers SET client_secret = ? WHERE id = ?")
                .bind(secret)
                .bind(id)
                .execute(&pool)
                .await?;
        }
    }
    if v.get("enabled").is_some() {
        sqlx::query("UPDATE oidc_providers SET enabled = ? WHERE id = ?")
            .bind(if crate::util::sb(&v, "enabled") { 1i64 } else { 0i64 })
            .bind(id)
            .execute(&pool)
            .await?;
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn oidc_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "settings").await?;
    sqlx::query("DELETE FROM oidc_providers WHERE id = ?").bind(id).execute(&pool).await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn api_tokens(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "tokens").await?;
    let rows = sqlx::query("SELECT id, name, created_at, last_used_at FROM api_tokens ORDER BY id DESC")
        .fetch_all(&pool)
        .await?;
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<i64, _>("id"),
                "name": r.get::<String, _>("name"),
                "created_at": r.get::<i64, _>("created_at"),
                "last_used_at": r.get::<i64, _>("last_used_at"),
            })
        })
        .collect();
    Ok(Json(json!(data)))
}

pub async fn api_token_create(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "tokens").await?;
    let v = parse_body(&body);
    let name = {
        let n = sv(&v, "name");
        if n.is_empty() { "token".to_string() } else { n }
    };
    let token = format!("rdpro_{}", rand_token(24));
    let hash = sha256_hex(token.as_bytes());
    let res = sqlx::query("INSERT INTO api_tokens (token_hash, name, created_at) VALUES (?, ?, ?)")
        .bind(&hash)
        .bind(&name)
        .bind(now())
        .execute(&pool)
        .await?;
    Ok(Json(json!({"ok": true, "id": res.last_insert_rowid(), "token": token})))
}

pub async fn api_token_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "tokens").await?;
    sqlx::query("DELETE FROM api_tokens WHERE id = ?").bind(id).execute(&pool).await?;
    Ok(Json(json!({"ok": true})))
}

/// Preset option names accepted by the client (`RustDesk2.toml` / builtin options) and their
/// sysinfo/assign JSON key.
const CLIENT_PRESETS: [(&str, &str); 10] = [
    ("user_name", "preset-user-name"),
    ("strategy_name", "preset-strategy-name"),
    ("device_group_name", "preset-device-group-name"),
    ("note", "preset-note"),
    ("device_username", "preset-device-username"),
    ("device_name", "preset-device-name"),
    ("address_book_name", "preset-address-book-name"),
    ("address_book_tag", "preset-address-book-tag"),
    ("address_book_alias", "preset-address-book-alias"),
    ("address_book_note", "preset-address-book-note"),
];

/// Collect preset values from a JSON body: `presets` object and/or top-level snake_case keys.
fn gather_presets(v: &Value) -> Value {
    let mut out = serde_json::Map::new();
    let nested = v.get("presets");
    for (k, _) in CLIENT_PRESETS {
        let val = nested.and_then(|p| p.get(k)).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let val = if val.is_empty() { sv(v, k) } else { val };
        if !val.is_empty() {
            out.insert(k.to_string(), json!(val));
        }
    }
    // Also accept explicit preset-* keys passed through.
    if let Some(obj) = v.as_object() {
        for (k, val) in obj {
            if k.starts_with("preset-") {
                if let Some(sv_) = val.as_str() {
                    if !sv_.is_empty() {
                        out.insert(k.clone(), json!(sv_));
                    }
                }
            }
        }
    }
    Value::Object(out)
}

fn toml_escape(s: &str) -> String {
    s.replace('\'', "").replace('\n', " ")
}

/// Build the client config + install scripts for the given server settings and presets.
fn render_client_artifacts(server: &str, api: &str, key: &str, presets: &Value, site: &str) -> Value {
    let mut toml_opts = String::new();
    toml_opts.push_str(&format!("custom-rendezvous-server = '{}'\n", toml_escape(server)));
    toml_opts.push_str(&format!("relay-server = '{}'\n", toml_escape(server)));
    toml_opts.push_str(&format!("api-server = '{}'\n", toml_escape(api)));
    if !key.is_empty() {
        toml_opts.push_str(&format!("key = '{}'\n", toml_escape(key)));
    }
    for (snake, opt) in CLIENT_PRESETS {
        if let Some(val) = presets.get(snake).and_then(|x| x.as_str()) {
            if !val.is_empty() {
                toml_opts.push_str(&format!("{opt} = '{}'\n", toml_escape(val)));
            }
        }
    }
    // passthrough preset-* keys (already option-named)
    if let Some(obj) = presets.as_object() {
        for (k, val) in obj {
            if k.starts_with("preset-") {
                if let Some(v) = val.as_str() {
                    if !v.is_empty() {
                        toml_opts.push_str(&format!("{k} = '{}'\n", toml_escape(v)));
                    }
                }
            }
        }
    }
    // de-dup preset lines (simple: keep last occurrence order as-is; duplicates are harmless in TOML? they would error -> dedup)
    let mut seen = std::collections::HashSet::new();
    let lines: Vec<&str> = toml_opts
        .lines()
        .rev()
        .filter(|l| seen.insert(l.split(" = ").next().unwrap_or(l).to_string()))
        .collect();
    let toml_body: Vec<&str> = lines.into_iter().rev().collect();
    let config_toml = format!("[options]\n{}\n", toml_body.join("\n"));
    let b64_toml = {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(config_toml.as_bytes())
    };
    let windows_ps1 = format!(
        r#"# RustDesk custom client config (generated by rustdesk-suite Pro{site_part})
$ErrorActionPreference = 'Stop'
$cfgDir = Join-Path $env:APPDATA 'RustDesk\config'
New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null
$toml = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{b64_toml}'))
Set-Content -Path (Join-Path $cfgDir 'RustDesk2.toml') -Value $toml -Encoding UTF8
Write-Host 'RustDesk config written to' (Join-Path $cfgDir 'RustDesk2.toml')
Write-Host 'Now install/run RustDesk, or download: https://github.com/rustdesk/rustdesk/releases/latest'
"#,
        site_part = if site.is_empty() { String::new() } else { format!(" ({site})") },
    );
    let linux_sh = format!(
        r#"#!/bin/sh
# RustDesk custom client config (generated by rustdesk-suite Pro)
mkdir -p "$HOME/.config/rustdesk"
echo '{b64_toml}' | base64 -d > "$HOME/.config/rustdesk/RustDesk2.toml"
echo "RustDesk config written to $HOME/.config/rustdesk/RustDesk2.toml"
"#
    );
    let macos_sh = format!(
        r#"#!/bin/sh
# RustDesk custom client config (generated by rustdesk-suite Pro)
mkdir -p "$HOME/Library/Preferences/com.carriez.RustDesk"
echo '{b64_toml}' | base64 -d > "$HOME/Library/Preferences/com.carriez.RustDesk/RustDesk2.toml"
echo "RustDesk config written to $HOME/Library/Preferences/com.carriez.RustDesk/RustDesk2.toml"
"#
    );
    json!({
        "config_toml": config_toml,
        "windows_ps1": windows_ps1,
        "linux_sh": linux_sh,
        "macos_sh": macos_sh,
        "download_url": "https://github.com/rustdesk/rustdesk/releases/latest",
        "presets": presets.clone(),
    })
}

/// POST /admin/api/client-gen — ad-hoc generation (presets accepted as top-level keys or `presets`).
pub async fn client_gen(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "clientgen").await?;
    let v = parse_body(&body);
    let server = sv(&v, "server").trim().to_string();
    if server.is_empty() {
        return Err(ApiError::bad("server is required (e.g. rustdesk.example.com)"));
    }
    let api = {
        let a = sv(&v, "api_server").trim().to_string();
        if a.is_empty() { format!("http://{server}:21114") } else { a }
    };
    let mut key = sv(&v, "key").trim().to_string();
    if key.is_empty() {
        key = setting(&pool, "hbbs_public_key").await.unwrap_or_default().trim().to_string();
    }
    let site = setting(&pool, "site_name").await.unwrap_or_default();
    let presets = gather_presets(&v);
    Ok(Json(render_client_artifacts(&server, &api, &key, &presets, &site)))
}

// ---- saved custom client profiles (versioned) ----

fn cc_json(r: &sqlx::sqlite::SqliteRow) -> Value {
    json!({
        "id": r.get::<i64, _>("id"),
        "name": r.get::<String, _>("name"),
        "server": r.get::<String, _>("server"),
        "api_server": r.get::<String, _>("api_server"),
        "key": r.get::<String, _>("key"),
        "presets": parse_json_obj(&r.get::<String, _>("presets")),
        "version": r.get::<i64, _>("version"),
        "created_at": r.get::<i64, _>("created_at"),
        "updated_at": r.get::<i64, _>("updated_at"),
    })
}

pub async fn custom_clients(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "clientgen").await?;
    let rows = sqlx::query("SELECT * FROM custom_clients ORDER BY id DESC").fetch_all(&pool).await?;
    let data: Vec<Value> = rows.iter().map(cc_json).collect();
    Ok(Json(json!(data)))
}

pub async fn custom_client_create(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "clientgen").await?;
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    let server = sv(&v, "server").trim().to_string();
    if name.is_empty() || server.is_empty() {
        return Err(ApiError::bad("name and server are required"));
    }
    let presets = gather_presets(&v);
    let t = now();
    let res = sqlx::query(
        "INSERT INTO custom_clients (name, server, api_server, key, presets, version, created_at, updated_at) VALUES (?, ?, ?, ?, ?, 1, ?, ?)",
    )
    .bind(&name)
    .bind(&server)
    .bind(sv(&v, "api_server").trim().to_string())
    .bind(sv(&v, "key").trim().to_string())
    .bind(presets.to_string())
    .bind(t)
    .bind(t)
    .execute(&pool)
    .await
    .map_err(|e| {
        if e.to_string().contains("UNIQUE") {
            ApiError::bad("client name already exists")
        } else {
            ApiError::from(e)
        }
    })?;
    let id = res.last_insert_rowid();
    audit_admin(&pool, &admin_user, "custom_client.create", json!({"id": id, "name": name})).await;
    Ok(Json(json!({"ok": true, "id": id})))
}

pub async fn custom_client_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "clientgen").await?;
    let v = parse_body(&body);
    sqlx::query("SELECT id FROM custom_clients WHERE id = ?")
        .bind(id)
        .fetch_optional(&pool)
        .await?
        .ok_or_else(|| ApiError::not_found("custom client not found"))?;
    for (key, col) in [("name", "name"), ("server", "server"), ("api_server", "api_server"), ("key", "key")] {
        if let Some(val) = v.get(key).and_then(|x| x.as_str()) {
            sqlx::query(&format!("UPDATE custom_clients SET {col} = ? WHERE id = ?"))
                .bind(val.trim())
                .bind(id)
                .execute(&pool)
                .await?;
        }
    }
    if v.get("presets").is_some() || v.get("user_name").is_some() {
        let presets = gather_presets(&v);
        sqlx::query("UPDATE custom_clients SET presets = ? WHERE id = ?")
            .bind(presets.to_string())
            .bind(id)
            .execute(&pool)
            .await?;
    }
    sqlx::query("UPDATE custom_clients SET version = version + 1, updated_at = ? WHERE id = ?")
        .bind(now())
        .bind(id)
        .execute(&pool)
        .await?;
    audit_admin(&pool, &admin_user, "custom_client.update", json!({"id": id})).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn custom_client_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "clientgen").await?;
    sqlx::query("DELETE FROM custom_clients WHERE id = ?").bind(id).execute(&pool).await?;
    audit_admin(&pool, &admin_user, "custom_client.delete", json!({"id": id})).await;
    Ok(Json(json!({"ok": true})))
}

/// POST /admin/api/custom-clients/{id}/render -> artifacts for the saved profile
pub async fn custom_client_render(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "clientgen").await?;
    let row = sqlx::query("SELECT * FROM custom_clients WHERE id = ?")
        .bind(id)
        .fetch_optional(&pool)
        .await?
        .ok_or_else(|| ApiError::not_found("custom client not found"))?;
    let server: String = row.get("server");
    let mut api: String = row.get("api_server");
    if api.is_empty() {
        api = format!("http://{server}:21114");
    }
    let mut key: String = row.get("key");
    if key.is_empty() {
        key = setting(&pool, "hbbs_public_key").await.unwrap_or_default().trim().to_string();
    }
    let presets = parse_json_obj(&row.get::<String, _>("presets"));
    let site = setting(&pool, "site_name").await.unwrap_or_default();
    let mut out = render_client_artifacts(&server, &api, &key, &presets, &site);
    out["name"] = json!(row.get::<String, _>("name"));
    out["version"] = json!(row.get::<i64, _>("version"));
    Ok(Json(out))
}

/// GET /admin/api/backup — consistent SQLite snapshot of pro.db (VACUUM INTO).
pub async fn backup(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Response> {
    require_scope(&pool, &headers, "settings").await?;
    let dir = crate::util::records_dir().parent().unwrap_or_else(|| std::path::Path::new(".")).to_path_buf();
    let tmp = dir.join(format!("backup-{}.db", new_guid()));
    let _ = tokio::fs::remove_file(&tmp).await;
    let tmp_str = tmp.to_string_lossy().replace('\'', "''");
    sqlx::raw_sql(&format!("VACUUM INTO '{tmp_str}'"))
        .execute(&pool)
        .await
        .map_err(|e| ApiError::internal(format!("backup failed: {e}")))?;
    let bytes = tokio::fs::read(&tmp).await.map_err(|e| ApiError::internal(format!("read backup: {e}")))?;
    let _ = tokio::fs::remove_file(&tmp).await;
    let mut resp = bytes.into_response();
    resp.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/octet-stream"));
    let disp = format!("attachment; filename=\"pro-backup-{}.db\"", now());
    if let Ok(hv) = header::HeaderValue::from_str(&disp) {
        resp.headers_mut().insert(header::CONTENT_DISPOSITION, hv);
    }
    Ok(resp)
}




// ---------------------------------------------------------------------------
// Console identity, roles, invites, SMTP test, console audit log
// ---------------------------------------------------------------------------

pub async fn audit_admin(pool: &SqlitePool, admin: &crate::model::User, action: &str, detail: Value) {
    let t = now();
    let data = json!({"admin": admin.name, "admin_id": admin.id, "detail": detail}).to_string();
    let _ = sqlx::query(
        "INSERT INTO audits (guid, ts, kind, action, note, data, user_id) VALUES (?, ?, 'console', ?, ?, ?, ?)",
    )
    .bind(new_guid())
    .bind(t)
    .bind(action)
    .bind(format!("{}: {}", admin.name, action))
    .bind(data)
    .bind(admin.id)
    .execute(pool)
    .await;
}

/// GET /admin/api/me — console identity + scopes (drives nav pruning in the web console).
pub async fn me(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let u = require_scope(&pool, &headers, "").await?;
    let scopes = console_scopes(&pool, &u).await;
    Ok(Json(json!({
        "id": u.id,
        "name": u.name,
        "display_name": u.display_name,
        "is_admin": u.is_admin,
        "scopes": scopes,
        "admin_role_id": u.admin_role_id,
        "control_role_id": u.control_role_id,
    })))
}

pub async fn roles(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "roles").await?;
    let rows = sqlx::query("SELECT * FROM roles ORDER BY kind, id").fetch_all(&pool).await?;
    let mut data = Vec::new();
    for r in rows {
        let id: i64 = r.get("id");
        let users: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM users WHERE admin_role_id = ? OR control_role_id = ?",
        )
        .bind(id)
        .bind(id)
        .fetch_one(&pool)
        .await?;
        data.push(json!({
            "id": id,
            "name": r.get::<String, _>("name"),
            "kind": r.get::<String, _>("kind"),
            "permissions": parse_json_obj(&r.get::<String, _>("permissions")),
            "note": r.get::<String, _>("note"),
            "user_count": users,
            "created_at": r.get::<i64, _>("created_at"),
        }));
    }
    Ok(Json(json!(data)))
}

pub async fn role_create(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "roles").await?;
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() {
        return Err(ApiError::bad("role name is empty"));
    }
    let kind = {
        let k = sv(&v, "kind");
        if k == "control" { "control".to_string() } else { "admin".to_string() }
    };
    let perms = v.get("permissions").cloned().unwrap_or_else(|| json!({}));
    let res = sqlx::query("INSERT INTO roles (name, kind, permissions, note, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(&name)
        .bind(&kind)
        .bind(perms.to_string())
        .bind(sv(&v, "note"))
        .bind(now())
        .execute(&pool)
        .await
        .map_err(|e| {
            if e.to_string().contains("UNIQUE") {
                ApiError::bad("role name already exists")
            } else {
                ApiError::from(e)
            }
        })?;
    let id = res.last_insert_rowid();
    audit_admin(&pool, &admin_user, "role.create", json!({"id": id, "name": name, "kind": kind})).await;
    Ok(Json(json!({"ok": true, "id": id})))
}

pub async fn role_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "roles").await?;
    let v = parse_body(&body);
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
        sqlx::query("UPDATE roles SET name = ? WHERE id = ?").bind(name).bind(id).execute(&pool).await?;
    }
    if let Some(kind) = v.get("kind").and_then(|x| x.as_str()) {
        let k = if kind == "control" { "control" } else { "admin" };
        sqlx::query("UPDATE roles SET kind = ? WHERE id = ?").bind(k).bind(id).execute(&pool).await?;
    }
    if let Some(perms) = v.get("permissions") {
        sqlx::query("UPDATE roles SET permissions = ? WHERE id = ?")
            .bind(perms.to_string())
            .bind(id)
            .execute(&pool)
            .await?;
    }
    if let Some(note) = v.get("note").and_then(|x| x.as_str()) {
        sqlx::query("UPDATE roles SET note = ? WHERE id = ?").bind(note).bind(id).execute(&pool).await?;
    }
    crate::auth::invalidate_role_scopes(id);
    audit_admin(&pool, &admin_user, "role.update", json!({"id": id})).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn role_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "roles").await?;
    sqlx::query("UPDATE users SET admin_role_id = NULL WHERE admin_role_id = ?").bind(id).execute(&pool).await?;
    sqlx::query("UPDATE users SET control_role_id = NULL WHERE control_role_id = ?").bind(id).execute(&pool).await?;
    sqlx::query("DELETE FROM roles WHERE id = ?").bind(id).execute(&pool).await?;
    crate::auth::invalidate_role_scopes(id);
    audit_admin(&pool, &admin_user, "role.delete", json!({"id": id})).await;
    Ok(Json(json!({"ok": true})))
}

/// POST /admin/api/invites {user_id, base_url?, send_email?} -> one-time set-password link (+ email)
pub async fn invite_create(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "users").await?;
    let v = parse_body(&body);
    let user_id = si(&v, "user_id");
    let user = user_by_id(&pool, user_id).await?.ok_or_else(|| ApiError::not_found("user not found"))?;
    let token = crate::util::rand_token(24);
    let hash = crate::util::sha256_hex(token.as_bytes());
    let t = now();
    sqlx::query("INSERT INTO invites (token_hash, user_id, email, expires_at, used, created_at) VALUES (?, ?, ?, ?, 0, ?)")
        .bind(&hash)
        .bind(user_id)
        .bind(&user.email)
        .bind(t + 7 * 86400)
        .bind(t)
        .execute(&pool)
        .await?;
    let base = {
        let b = sv(&v, "base_url").trim().trim_end_matches('/').to_string();
        if b.is_empty() { setting(&pool, "api_base_url").await.unwrap_or_default().trim_end_matches('/').to_string() } else { b }
    };
    let url = format!("{base}/invite?token={token}");
    let mut emailed = false;
    let mut email_error = String::new();
    let send_mail = crate::util::sb(&v, "send_email");
    if send_mail {
        if user.email.is_empty() {
            email_error = "user has no email".into();
        } else {
            let site = setting(&pool, "site_name").await.unwrap_or_default();
            let subject = format!("[{}] 邀请你加入控制台", if site.is_empty() { "RustDesk" } else { &site });
            let text = format!(
                "你好 {},\n\n管理员邀请你设置账号密码：\n{}\n\n链接 7 天内有效。\n",
                user.name, url
            );
            match crate::smtp::send(&pool, &user.email, &subject, &text).await {
                Ok(()) => emailed = true,
                Err(e) => email_error = e,
            }
        }
    }
    audit_admin(&pool, &admin_user, "invite.create", json!({"user_id": user_id, "emailed": emailed})).await;
    Ok(Json(json!({"ok": true, "url": url, "emailed": emailed, "email_error": email_error})))
}

/// POST /admin/api/smtp/test {to}
pub async fn smtp_test(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "settings").await?;
    let v = parse_body(&body);
    let to = sv(&v, "to");
    if to.is_empty() {
        return Err(ApiError::bad("recipient required"));
    }
    match crate::smtp::send(&pool, &to, "RustDesk Suite SMTP test", "This is a test email from rustdesk-pro.").await {
        Ok(()) => Ok(Json(json!({"ok": true}))),
        Err(e) => Ok(Json(json!({"ok": false, "error": e}))),
    }
}


// ---------------------------------------------------------------------------
// User groups (user-group -> device-group access grants) + sessions + AB recycle bin
// ---------------------------------------------------------------------------

pub async fn user_groups(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "groups").await?;
    let rows = sqlx::query("SELECT * FROM user_groups ORDER BY id").fetch_all(&pool).await?;
    let mut data = Vec::new();
    for r in rows {
        let id: i64 = r.get("id");
        let members = sqlx::query(
            "SELECT m.user_id, COALESCE(u.name, '') AS user_name FROM user_group_members m LEFT JOIN users u ON u.id = m.user_id WHERE m.group_id = ? ORDER BY m.user_id",
        )
        .bind(id)
        .fetch_all(&pool)
        .await?;
        let dgs = sqlx::query(
            "SELECT g.device_group_id, COALESCE(d.name, '') AS name FROM user_group_device_groups g LEFT JOIN device_groups d ON d.id = g.device_group_id WHERE g.group_id = ? ORDER BY g.device_group_id",
        )
        .bind(id)
        .fetch_all(&pool)
        .await?;
        data.push(json!({
            "id": id,
            "name": r.get::<String, _>("name"),
            "note": r.get::<String, _>("note"),
            "created_at": r.get::<i64, _>("created_at"),
            "members": members.iter().map(|m| json!({"user_id": m.get::<i64, _>("user_id"), "user_name": m.get::<String, _>("user_name")})).collect::<Vec<_>>(),
            "device_groups": dgs.iter().map(|g| json!({"device_group_id": g.get::<i64, _>("device_group_id"), "name": g.get::<String, _>("name")})).collect::<Vec<_>>(),
        }));
    }
    Ok(Json(json!(data)))
}

pub async fn user_group_create(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "groups").await?;
    let v = parse_body(&body);
    let name = sv(&v, "name").trim().to_string();
    if name.is_empty() {
        return Err(ApiError::bad("group name is empty"));
    }
    let res = sqlx::query("INSERT INTO user_groups (name, note, created_at) VALUES (?, ?, ?)")
        .bind(&name)
        .bind(sv(&v, "note"))
        .bind(now())
        .execute(&pool)
        .await
        .map_err(|e| {
            if e.to_string().contains("UNIQUE") {
                ApiError::bad("group name already exists")
            } else {
                ApiError::from(e)
            }
        })?;
    let id = res.last_insert_rowid();
    audit_admin(&pool, &admin_user, "user_group.create", json!({"id": id, "name": name})).await;
    Ok(Json(json!({"ok": true, "id": id})))
}

pub async fn user_group_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "groups").await?;
    let v = parse_body(&body);
    if let Some(name) = v.get("name").and_then(|x| x.as_str()) {
        sqlx::query("UPDATE user_groups SET name = ? WHERE id = ?").bind(name).bind(id).execute(&pool).await?;
    }
    if let Some(note) = v.get("note").and_then(|x| x.as_str()) {
        sqlx::query("UPDATE user_groups SET note = ? WHERE id = ?").bind(note).bind(id).execute(&pool).await?;
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn user_group_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "groups").await?;
    sqlx::query("DELETE FROM user_group_members WHERE group_id = ?").bind(id).execute(&pool).await?;
    sqlx::query("DELETE FROM user_group_device_groups WHERE group_id = ?").bind(id).execute(&pool).await?;
    sqlx::query("DELETE FROM user_groups WHERE id = ?").bind(id).execute(&pool).await?;
    audit_admin(&pool, &admin_user, "user_group.delete", json!({"id": id})).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn user_group_add_member(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "groups").await?;
    let v = parse_body(&body);
    let user_id = si(&v, "user_id");
    if user_id <= 0 {
        return Err(ApiError::bad("user_id required"));
    }
    sqlx::query("INSERT OR IGNORE INTO user_group_members (group_id, user_id) VALUES (?, ?)")
        .bind(id)
        .bind(user_id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn user_group_remove_member(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path((id, user_id)): Path<(i64, i64)>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "groups").await?;
    sqlx::query("DELETE FROM user_group_members WHERE group_id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .execute(&pool)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn user_group_add_devgroup(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "groups").await?;
    let v = parse_body(&body);
    let dg = si(&v, "device_group_id");
    if dg <= 0 {
        return Err(ApiError::bad("device_group_id required"));
    }
    sqlx::query("INSERT OR IGNORE INTO user_group_device_groups (group_id, device_group_id) VALUES (?, ?)")
        .bind(id)
        .bind(dg)
        .execute(&pool)
        .await?;
    Ok(Json(json!({"ok": true})))
}

pub async fn user_group_remove_devgroup(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path((id, dg)): Path<(i64, i64)>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "groups").await?;
    sqlx::query("DELETE FROM user_group_device_groups WHERE group_id = ? AND device_group_id = ?")
        .bind(id)
        .bind(dg)
        .execute(&pool)
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ---- user sessions ----

pub async fn user_sessions(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "users").await?;
    let rows = sqlx::query(
        "SELECT token_hash, device_id, created_at, last_used_at, expires_at FROM auth_tokens WHERE user_id = ? ORDER BY last_used_at DESC",
    )
    .bind(id)
    .fetch_all(&pool)
    .await?;
    let t = now();
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            let hash: String = r.get("token_hash");
            let expires_at: i64 = r.get("expires_at");
            json!({
                "key": &hash[..hash.len().min(12)],
                "device_id": r.get::<String, _>("device_id"),
                "created_at": r.get::<i64, _>("created_at"),
                "last_used_at": r.get::<i64, _>("last_used_at"),
                "expires_at": expires_at,
                "expired": expires_at < t,
            })
        })
        .collect();
    Ok(Json(json!(data)))
}

pub async fn user_session_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "users").await?;
    let v = parse_body(&body);
    let key = sv(&v, "key");
    if key.len() < 6 {
        return Err(ApiError::bad("key required"));
    }
    let res = sqlx::query("DELETE FROM auth_tokens WHERE user_id = ? AND token_hash LIKE ?")
        .bind(id)
        .bind(format!("{key}%"))
        .execute(&pool)
        .await?;
    audit_admin(&pool, &admin_user, "user.session_delete", json!({"user_id": id, "removed": res.rows_affected()})).await;
    Ok(Json(json!({"ok": true, "removed": res.rows_affected()})))
}

pub async fn user_logout_all(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "users").await?;
    let res = sqlx::query("DELETE FROM auth_tokens WHERE user_id = ?").bind(id).execute(&pool).await?;
    audit_admin(&pool, &admin_user, "user.logout_all", json!({"user_id": id, "removed": res.rows_affected()})).await;
    Ok(Json(json!({"ok": true, "removed": res.rows_affected()})))
}

// ---- address-book recycle bin ----

pub async fn ab_bin_list(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "addressbooks").await?;
    let ab = q.get("ab").cloned().unwrap_or_default();
    let rows = if ab.is_empty() {
        sqlx::query("SELECT * FROM ab_bin ORDER BY id DESC").fetch_all(&pool).await?
    } else {
        sqlx::query("SELECT * FROM ab_bin WHERE ab_guid = ? ORDER BY id DESC").bind(&ab).fetch_all(&pool).await?
    };
    let mut data = Vec::new();
    for r in rows {
        let data_str: String = r.get("data");
        let d: Value = serde_json::from_str(&data_str).unwrap_or(Value::Null);
        data.push(json!({
            "id": r.get::<i64, _>("id"),
            "ab_guid": r.get::<String, _>("ab_guid"),
            "peer_id": r.get::<String, _>("peer_id"),
            "deleted_at": r.get::<i64, _>("deleted_at"),
            "peer": d,
        }));
    }
    Ok(Json(json!(data)))
}

pub async fn ab_bin_restore(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "addressbooks").await?;
    let v = parse_body(&body);
    let id = si(&v, "id");
    let row = sqlx::query("SELECT ab_guid, data FROM ab_bin WHERE id = ?")
        .bind(id)
        .fetch_optional(&pool)
        .await?
        .ok_or_else(|| ApiError::not_found("bin entry not found"))?;
    let ab_guid: String = row.get("ab_guid");
    let data_str: String = row.get("data");
    let d: Value = serde_json::from_str(&data_str).unwrap_or_else(|_| json!({}));
    let g = |k: &str| d.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    sqlx::query(
        "INSERT OR REPLACE INTO ab_peers (ab_guid, id, hash, password, alias, note, username, hostname, platform, tags, force_always_relay, rdp_port, rdp_username, login_name, device_group_name, same_server, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&ab_guid)
    .bind(g("id"))
    .bind(g("hash"))
    .bind(g("password"))
    .bind(g("alias"))
    .bind(g("note"))
    .bind(g("username"))
    .bind(g("hostname"))
    .bind(g("platform"))
    .bind({
        let t = g("tags");
        if t.is_empty() { "[]".to_string() } else { t }
    })
    .bind(g("force_always_relay"))
    .bind(g("rdp_port"))
    .bind(g("rdp_username"))
    .bind(g("login_name"))
    .bind(g("device_group_name"))
    .bind(d.get("same_server").and_then(|x| x.as_i64()))
    .bind(now())
    .execute(&pool)
    .await?;
    sqlx::query("DELETE FROM ab_bin WHERE id = ?").bind(id).execute(&pool).await?;
    audit_admin(&pool, &admin_user, "ab_bin.restore", json!({"id": id})).await;
    Ok(Json(json!({"ok": true})))
}

pub async fn ab_bin_clear(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "addressbooks").await?;
    let ab = q.get("ab").cloned().unwrap_or_default();
    if ab.is_empty() {
        sqlx::query("DELETE FROM ab_bin").execute(&pool).await?;
    } else {
        sqlx::query("DELETE FROM ab_bin WHERE ab_guid = ?").bind(&ab).execute(&pool).await?;
    }
    audit_admin(&pool, &admin_user, "ab_bin.clear", json!({"ab": ab})).await;
    Ok(Json(json!({"ok": true})))
}


/// GET /admin/api/team-info — organization/team profile shown in the console.
pub async fn team_info(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "").await?;
    let devices: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices").fetch_one(&pool).await?;
    let users: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&pool).await?;
    Ok(Json(json!({
        "name": setting(&pool, "team_name").await.unwrap_or_default(),
        "contact": setting(&pool, "team_contact").await.unwrap_or_default(),
        "note": setting(&pool, "team_note").await.unwrap_or_default(),
        "site_name": setting(&pool, "site_name").await.unwrap_or_default(),
        "version": env!("CARGO_PKG_VERSION"),
        "devices_total": devices,
        "users_total": users,
    })))
}


// ---------------------------------------------------------------------------
// GeoIP (GeoLite2-Country mmdb): status / download-update / manual upload
// ---------------------------------------------------------------------------

/// GET /admin/api/geoip/status
pub async fn geoip_status(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    require_scope(&pool, &headers, "settings").await?;
    let mut v = crate::geoip::status_json();
    if let Some(obj) = v.as_object_mut() {
        obj.insert("proxy".into(), json!(setting(&pool, "geoip_proxy").await.unwrap_or_default()));
        obj.insert("url".into(), json!(crate::geoip::effective_url(&pool).await));
        obj.insert("default_url".into(), json!(crate::geoip::DEFAULT_GEOIP_URL));
    }
    Ok(Json(v))
}

/// POST /admin/api/geoip/update — download the mmdb from GitHub (proxy honoured) and install it.
pub async fn geoip_update(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "settings").await?;
    let out = crate::geoip::download(&pool).await?;
    audit_admin(&pool, &admin_user, "geoip.update", json!({"size": out.get("size"), "proxied": out.get("proxied")})).await;
    Ok(Json(out))
}

/// POST /admin/api/geoip/upload — install a manually supplied GeoLite2-Country.mmdb (raw body).
pub async fn geoip_upload(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> ApiResult<Json<Value>> {
    let admin_user = require_scope(&pool, &headers, "settings").await?;
    let (size, build_epoch) = crate::geoip::save_bytes(&body)?;
    audit_admin(&pool, &admin_user, "geoip.upload", json!({"size": size})).await;
    let mut out = crate::geoip::status_json();
    out["ok"] = json!(true);
    out["build_epoch"] = json!(build_epoch);
    Ok(Json(out))
}

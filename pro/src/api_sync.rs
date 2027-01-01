//! Host-process endpoints: /api/sysinfo, /api/heartbeat (strategy + disconnect), /api/switch-grant,
//! and session recording upload (/api/record).
use crate::model::{device_by_id, user_by_name, Device};
use crate::util::{now, parse_body, sanitize_filename, si, sv, ApiError, ApiResult};
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::Json;
use serde_json::{json, Map, Value};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

fn json_str_array_of_i64(v: &Value) -> Vec<i64> {
    match v {
        Value::Array(a) => a.iter().filter_map(|x| x.as_i64()).collect(),
        _ => Vec::new(),
    }
}

/// POST /api/sysinfo -> plain text `SYSINFO_UPDATED` (this exact text turns on the client's Pro mode).
pub async fn sysinfo(State(pool): State<SqlitePool>, body: String) -> String {
    match sysinfo_inner(&pool, &body).await {
        Ok(id_found) => {
            if id_found {
                "SYSINFO_UPDATED".to_string()
            } else {
                "ID_NOT_FOUND".to_string()
            }
        }
        Err(e) => {
            log::error!("sysinfo error: {e}");
            "SYSINFO_UPDATED".to_string()
        }
    }
}

async fn sysinfo_inner(pool: &SqlitePool, body: &str) -> ApiResult<bool> {
    let v = parse_body(body);
    let id = sv(&v, "id");
    if id.is_empty() || id.len() > 253 {
        return Ok(false);
    }
    let uuid = sv(&v, "uuid");
    let mut username = sv(&v, "username");
    let mut hostname = sv(&v, "hostname");
    // preset-* from deployed/assigned clients override the reported values.
    if !sv(&v, "preset-device-username").is_empty() {
        username = sv(&v, "preset-device-username");
    }
    if !sv(&v, "preset-device-name").is_empty() {
        hostname = sv(&v, "preset-device-name");
    }
    let os = sv(&v, "os");
    let version = sv(&v, "version");
    let cpu = sv(&v, "cpu");
    let memory = sv(&v, "memory");
    let t = now();
    let mut info = v.clone();
    if info.is_object() {
        info["device_name"] = json!(hostname);
        info["username"] = json!(username);
    }
    let info_str = info.to_string();

    match device_by_id(pool, &id).await? {
        Some(_) => {
            sqlx::query(
                "UPDATE devices SET uuid = CASE WHEN ? <> '' THEN ? ELSE uuid END, username = ?, hostname = ?, os = ?, version = ?, cpu = ?, memory = ?, info = ?, last_seen_at = ?, updated_at = ? WHERE id = ?",
            )
            .bind(&uuid)
            .bind(&uuid)
            .bind(&username)
            .bind(&hostname)
            .bind(&os)
            .bind(&version)
            .bind(&cpu)
            .bind(&memory)
            .bind(&info_str)
            .bind(t)
            .bind(t)
            .bind(&id)
            .execute(pool)
            .await?;
        }
        None => {
            sqlx::query(
                "INSERT INTO devices (id, uuid, username, hostname, os, version, cpu, memory, info, created_at, updated_at, last_seen_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(&uuid)
            .bind(&username)
            .bind(&hostname)
            .bind(&os)
            .bind(&version)
            .bind(&cpu)
            .bind(&memory)
            .bind(&info_str)
            .bind(t)
            .bind(t)
            .bind(t)
            .execute(pool)
            .await?;
        }
    }

    // Apply one-time provision presets (from custom client / assign CLI).
    let mut dev = device_by_id(pool, &id).await?.unwrap_or_default();
    if dev.user_id.is_none() {
        let preset_user = sv(&v, "preset-user-name");
        if !preset_user.is_empty() {
            if let Some(u) = user_by_name(pool, &preset_user).await? {
                sqlx::query("UPDATE devices SET user_id = ? WHERE id = ?").bind(u.id).bind(&id).execute(pool).await?;
                dev.user_id = Some(u.id);
            }
        }
    }
    if dev.device_group_id.is_none() {
        let gname = sv(&v, "preset-device-group-name");
        if !gname.is_empty() {
            let gid = ensure_group(pool, &gname).await?;
            sqlx::query("UPDATE devices SET device_group_id = ? WHERE id = ?").bind(gid).bind(&id).execute(pool).await?;
            dev.device_group_id = Some(gid);
        }
    }
    if dev.note.is_empty() {
        let note = sv(&v, "preset-note");
        if !note.is_empty() {
            sqlx::query("UPDATE devices SET note = ? WHERE id = ?").bind(&note).bind(&id).execute(pool).await?;
        }
    }
    if dev.strategy_id.is_none() {
        let sname = sv(&v, "preset-strategy-name");
        if !sname.is_empty() {
            if let Some(sid) = sqlx::query_scalar::<_, i64>("SELECT id FROM strategies WHERE name = ?")
                .bind(&sname)
                .fetch_optional(pool)
                .await?
            {
                sqlx::query("UPDATE devices SET strategy_id = ? WHERE id = ?").bind(sid).bind(&id).execute(pool).await?;
            }
        }
    }
    // Address book preset: add this device as a peer into the given address book.
    let ab_name = sv(&v, "preset-address-book-name");
    if !ab_name.is_empty() {
        let target = if !sv(&v, "preset-user-name").is_empty() {
            user_by_name(pool, &sv(&v, "preset-user-name"))
                .await?
                .map(|u| crate::api_ab::personal_guid(pool, u.id))
        } else {
            None
        };
        let ab_guid = match target {
            Some(fut) => Some(fut.await?),
            None => sqlx::query_scalar::<_, String>("SELECT guid FROM ab_profiles WHERE name = ?")
                .bind(&ab_name)
                .fetch_optional(pool)
                .await?,
        };
        if let Some(guid) = ab_guid {
            let tag = sv(&v, "preset-address-book-tag");
            let tags = if tag.is_empty() { json!([]) } else { json!([tag]) };
            let alias = sv(&v, "preset-address-book-alias");
            let note = sv(&v, "preset-address-book-note");
            sqlx::query(
                "INSERT INTO ab_peers (ab_guid, id, alias, note, tags, hostname, username, platform, updated_at) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT(ab_guid, id) DO UPDATE SET alias = CASE WHEN excluded.alias <> '' THEN excluded.alias ELSE alias END, \
                   note = CASE WHEN excluded.note <> '' THEN excluded.note ELSE note END, updated_at = excluded.updated_at",
            )
            .bind(&guid)
            .bind(&id)
            .bind(&alias)
            .bind(&note)
            .bind(tags.to_string())
            .bind(&hostname)
            .bind(&username)
            .bind(&os)
            .bind(t)
            .execute(pool)
            .await?;
        }
    }
    Ok(true)
}

pub async fn ensure_group(pool: &SqlitePool, name: &str) -> ApiResult<i64> {
    if let Some(id) = sqlx::query_scalar::<_, i64>("SELECT id FROM device_groups WHERE name = ?")
        .bind(name)
        .fetch_optional(pool)
        .await?
    {
        return Ok(id);
    }
    let res = sqlx::query("INSERT INTO device_groups (name, created_at) VALUES (?, ?)")
        .bind(name)
        .bind(now())
        .execute(pool)
        .await?;
    Ok(res.last_insert_rowid())
}

/// POST /api/sysinfo_ver (dead path for custom servers; kept for completeness)
pub async fn sysinfo_ver() -> String {
    "0.1.0".to_string()
}

/// Resolve the effective strategy for a device: device > owner user > device group.
async fn effective_strategy(pool: &SqlitePool, dev: &Device) -> ApiResult<Option<(String, String, i64)>> {
    let mut sid = dev.strategy_id;
    if sid.is_none() {
        if let Some(uid) = dev.user_id {
            sid = sqlx::query_scalar::<_, Option<i64>>("SELECT strategy_id FROM users WHERE id = ?")
                .bind(uid)
                .fetch_one(pool)
                .await
                .unwrap_or(None);
        }
    }
    if sid.is_none() {
        if let Some(gid) = dev.device_group_id {
            sid = sqlx::query_scalar::<_, Option<i64>>("SELECT strategy_id FROM device_groups WHERE id = ?")
                .bind(gid)
                .fetch_one(pool)
                .await
                .unwrap_or(None);
        }
    }
    let Some(sid) = sid else { return Ok(None) };
    let row = sqlx::query("SELECT config_options, extra, updated_at FROM strategies WHERE id = ?")
        .bind(sid)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => Ok(Some((r.get("config_options"), r.get("extra"), r.get("updated_at")))),
        None => Ok(None),
    }
}

/// POST /api/heartbeat -> {strategy?, modified_at?, disconnect?, sysinfo?}
pub async fn heartbeat(State(pool): State<SqlitePool>, body: String) -> ApiResult<Json<Value>> {
    let v = parse_body(&body);
    let id = sv(&v, "id");
    let mut resp = Map::new();
    if id.is_empty() {
        return Ok(Json(Value::Object(resp)));
    }
    let Some(dev) = device_by_id(&pool, &id).await? else {
        return Ok(Json(Value::Object(resp)));
    };
    let t = now();
    let conns = json_str_array_of_i64(v.get("conns").unwrap_or(&Value::Null));
    let conns_str = serde_json::to_string(&conns).unwrap_or_else(|_| "[]".into());
    sqlx::query("UPDATE devices SET last_seen_at = ?, online_conns = ? WHERE id = ?")
        .bind(t)
        .bind(&conns_str)
        .bind(&id)
        .execute(&pool)
        .await?;

    // Pending disconnect requests (from web console "kick session").
    let pending = json_str_array_of_i64(&serde_json::from_str(&dev.disconnect_conns).unwrap_or(Value::Null));
    if !pending.is_empty() {
        resp.insert("disconnect".into(), json!(pending));
        sqlx::query("UPDATE devices SET disconnect_conns = '[]' WHERE id = ?")
            .bind(&id)
            .execute(&pool)
            .await?;
    }
    if dev.force_sysinfo {
        resp.insert("sysinfo".into(), json!(true));
        sqlx::query("UPDATE devices SET force_sysinfo = 0 WHERE id = ?")
            .bind(&id)
            .execute(&pool)
            .await?;
    }

    // Strategy push.
    if let Some((cfg_str, extra_str, updated_at)) = effective_strategy(&pool, &dev).await? {
        let client_modified = si(&v, "modified_at");
        if client_modified != updated_at {
            let cfg: Value = serde_json::from_str(&cfg_str).unwrap_or_else(|_| json!({}));
            let extra: Value = serde_json::from_str(&extra_str).unwrap_or_else(|_| json!({}));
            resp.insert("strategy".into(), json!({ "config_options": cfg, "extra": extra }));
            resp.insert("modified_at".into(), json!(updated_at));
        }
    }
    Ok(Json(Value::Object(resp)))
}

/// POST /api/switch-grant — verify timestamp window and remember the grant.
pub async fn switch_grant(State(pool): State<SqlitePool>, body: String) -> ApiResult<Json<Value>> {
    let v = parse_body(&body);
    let verifier = sv(&v, "switch_code_verifier");
    let device_id = sv(&v, "id");
    let ts: i64 = sv(&v, "timestamp").parse().unwrap_or(0);
    let t = now();
    if verifier.is_empty() {
        return Ok(Json(json!({"accepted": false, "server_time": t})));
    }
    if (t - ts).abs() > 300 {
        return Ok(Json(json!({"accepted": false, "server_time": t})));
    }
    sqlx::query("INSERT OR REPLACE INTO switch_grants (verifier, device_id, ts) VALUES (?, ?, ?)")
        .bind(&verifier)
        .bind(&device_id)
        .bind(ts)
        .execute(&pool)
        .await?;
    Ok(Json(json!({"accepted": true})))
}

/// Unauthenticated upload endpoint: cap total stored bytes (setting `record_quota_mb`,
/// default 1024 MiB, `0` = unlimited) so anyone reaching the port cannot fill the disk.
async fn record_quota_bytes(pool: &SqlitePool) -> i64 {
    let mb: i64 = crate::model::setting(pool, "record_quota_mb")
        .await
        .unwrap_or_default()
        .trim()
        .parse()
        .unwrap_or(1024);
    if mb <= 0 {
        i64::MAX
    } else {
        mb.saturating_mul(1024 * 1024)
    }
}

async fn record_quota_check(pool: &SqlitePool, name: &str, new_size: i64) -> ApiResult<()> {
    let quota = record_quota_bytes(pool).await;
    if quota == i64::MAX {
        return Ok(());
    }
    let cur: i64 = sqlx::query_scalar("SELECT size FROM records WHERE name = ?")
        .bind(name)
        .fetch_optional(pool)
        .await?
        .unwrap_or(0);
    let total: i64 = sqlx::query_scalar("SELECT COALESCE(SUM(size), 0) FROM records")
        .fetch_one(pool)
        .await?;
    if total - cur + new_size > quota {
        return Err(ApiError::bad("record storage quota exceeded"));
    }
    Ok(())
}

/// POST /api/record?type=new|part|tail|remove&file=...&offset=&length=  (raw body, no auth)
pub async fn record_upload(
    State(pool): State<SqlitePool>,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let typ = q.get("type").cloned().unwrap_or_default();
    let file_raw = q.get("file").cloned().unwrap_or_default();
    let file = sanitize_filename(&file_raw);
    if file.is_empty() {
        return Err(ApiError::bad("missing file"));
    }
    let dir = crate::util::records_dir();
    let path = dir.join(&file);
    let t = now();
    match typ.as_str() {
        "new" => {
            record_quota_check(&pool, &file, 0).await?;
            let _ = tokio::fs::create_dir_all(dir).await;
            tokio::fs::write(&path, b"").await.map_err(|e| ApiError::internal(format!("write: {e}")))?;
            sqlx::query(
                "INSERT INTO records (name, size, created_at, updated_at) VALUES (?, 0, ?, ?) \
                 ON CONFLICT(name) DO UPDATE SET size = 0, head = NULL, updated_at = excluded.updated_at",
            )
            .bind(&file)
            .bind(t)
            .bind(t)
            .execute(&pool)
            .await?;
        }
        "part" => {
            use tokio::io::{AsyncSeekExt, AsyncWriteExt};
            let offset: u64 = q.get("offset").and_then(|s| s.parse().ok()).unwrap_or(0);
            record_quota_check(&pool, &file, (offset + body.len() as u64) as i64).await?;
            let _ = tokio::fs::create_dir_all(dir).await;
            let mut f = tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .open(&path)
                .await
                .map_err(|e| ApiError::internal(format!("open: {e}")))?;
            f.seek(std::io::SeekFrom::Start(offset))
                .await
                .map_err(|e| ApiError::internal(format!("seek: {e}")))?;
            f.write_all(&body).await.map_err(|e| ApiError::internal(format!("write: {e}")))?;
            f.flush().await.ok();
            let new_size = offset + body.len() as u64;
            let existing: Option<i64> = sqlx::query_scalar("SELECT size FROM records WHERE name = ?")
                .bind(&file)
                .fetch_optional(&pool)
                .await?;
            let size = new_size.max(existing.unwrap_or(0) as u64) as i64;
            sqlx::query(
                "INSERT INTO records (name, size, created_at, updated_at) VALUES (?, ?, ?, ?) \
                 ON CONFLICT(name) DO UPDATE SET size = excluded.size, updated_at = excluded.updated_at",
            )
            .bind(&file)
            .bind(size)
            .bind(t)
            .bind(t)
            .execute(&pool)
            .await?;
        }
        "tail" => {
            let head = body.slice(..body.len().min(1024)).to_vec();
            sqlx::query(
                "INSERT INTO records (name, head, created_at, updated_at) VALUES (?, ?, ?, ?) \
                 ON CONFLICT(name) DO UPDATE SET head = excluded.head, updated_at = excluded.updated_at",
            )
            .bind(&file)
            .bind(&head)
            .bind(t)
            .bind(t)
            .execute(&pool)
            .await?;
        }
        "remove" => {
            let _ = tokio::fs::remove_file(&path).await;
            sqlx::query("DELETE FROM records WHERE name = ?").bind(&file).execute(&pool).await?;
        }
        _ => return Err(ApiError::bad("unknown type")),
    }
    Ok(Json(json!({})))
}

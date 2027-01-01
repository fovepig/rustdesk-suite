//! Address book API (multi-AB client contract) + legacy single-AB endpoints.
use crate::auth::auth_user;
use crate::model::{setting, User};
use crate::util::{new_guid, now, page_bounds, parse_body, sv, ApiError, ApiResult};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

pub async fn personal_guid(pool: &SqlitePool, user_id: i64) -> Result<String, sqlx::Error> {
    if let Some(g) = sqlx::query_scalar::<_, String>("SELECT guid FROM ab_personal WHERE user_id = ?")
        .bind(user_id)
        .fetch_optional(pool)
        .await?
    {
        return Ok(g);
    }
    let guid = new_guid();
    sqlx::query("INSERT OR IGNORE INTO ab_personal (user_id, guid) VALUES (?, ?)")
        .bind(user_id)
        .bind(&guid)
        .execute(pool)
        .await?;
    let g: String = sqlx::query_scalar("SELECT guid FROM ab_personal WHERE user_id = ?")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    Ok(g)
}

/// Returns (is_personal, rule) for the user over the given AB guid.
pub async fn resolve_ab(pool: &SqlitePool, user: &User, guid: &str) -> ApiResult<(bool, i64)> {
    if guid.is_empty() {
        return Err(ApiError::bad("Invalid address book"));
    }
    let pg = personal_guid(pool, user.id).await?;
    if guid == pg {
        return Ok((true, 3));
    }
    let row = sqlx::query_as::<_, (i64, i64)>("SELECT owner_id, rule FROM ab_profiles WHERE guid = ?")
        .bind(guid)
        .fetch_optional(pool)
        .await?;
    let Some((owner_id, rule)) = row else {
        return Err(ApiError::not_found("Address book not found"));
    };
    if owner_id == user.id || crate::auth::has_scope(pool, user, "addressbooks").await {
        return Ok((false, 3.max(rule)));
    }
    let grant = sqlx::query_scalar::<_, i64>("SELECT rule FROM ab_grants WHERE guid = ? AND user_id = ?")
        .bind(guid)
        .bind(user.id)
        .fetch_optional(pool)
        .await?;
    match grant {
        Some(r) => Ok((false, r)),
        None => Err(ApiError::forbidden("No permission for this address book")),
    }
}

fn ensure_writable(rule: i64) -> ApiResult<()> {
    if rule < 2 {
        Err(ApiError::forbidden("No permission to modify this address book"))
    } else {
        Ok(())
    }
}

fn peer_json(r: &SqliteRow, personal: bool) -> Result<Value, sqlx::Error> {
    let tags_str: String = r.try_get("tags")?;
    let tags: Value = serde_json::from_str(&tags_str).unwrap_or_else(|_| json!([]));
    let mut v = json!({
        "id": r.try_get::<String, _>("id")?,
        "username": r.try_get::<String, _>("username")?,
        "hostname": r.try_get::<String, _>("hostname")?,
        "device_name": r.try_get::<String, _>("hostname")?,
        "device_username": r.try_get::<String, _>("username")?,
        "platform": r.try_get::<String, _>("platform")?,
        "alias": r.try_get::<String, _>("alias")?,
        "tags": tags,
        "forceAlwaysRelay": r.try_get::<String, _>("force_always_relay")?,
        "rdpPort": r.try_get::<String, _>("rdp_port")?,
        "rdpUsername": r.try_get::<String, _>("rdp_username")?,
        "loginName": r.try_get::<String, _>("login_name")?,
        "device_group_name": r.try_get::<String, _>("device_group_name")?,
        "note": r.try_get::<String, _>("note")?,
    });
    if personal {
        v["hash"] = json!(r.try_get::<String, _>("hash")?);
    } else {
        v["password"] = json!(r.try_get::<String, _>("password")?);
    }
    let same: Option<i64> = r.try_get("same_server")?;
    if let Some(s) = same {
        v["same_server"] = json!(s != 0);
    }
    Ok(v)
}

fn tags_field(v: &Value) -> String {
    match v.get("tags") {
        Some(Value::Array(_)) => v["tags"].to_string(),
        _ => "[]".to_string(),
    }
}

// ---------------------------------------------------------------------------
// /api/ab/personal, /api/ab/settings, shared profiles
// ---------------------------------------------------------------------------

pub async fn ab_personal(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    let guid = personal_guid(&pool, user.id).await?;
    Ok(Json(json!({ "guid": guid })))
}

pub async fn ab_settings(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = auth_user(&pool, &headers).await?;
    let max: i64 = setting(&pool, "max_peer_one_ab").await.unwrap_or_default().parse().unwrap_or(0);
    Ok(Json(json!({ "max_peer_one_ab": max })))
}

pub async fn ab_shared_profiles(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    let (_current, page_size, offset) = page_bounds(&q);
    // Accessible profiles: owned, granted, or (admin) all.
    let (total, rows) = if crate::auth::has_scope(&pool, &user, "addressbooks").await {
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ab_profiles").fetch_one(&pool).await?;
        let rows = sqlx::query("SELECT * FROM ab_profiles ORDER BY created_at LIMIT ? OFFSET ?")
            .bind(page_size)
            .bind(offset)
            .fetch_all(&pool)
            .await?;
        (total, rows)
    } else {
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM ab_profiles p WHERE p.owner_id = ? OR EXISTS (SELECT 1 FROM ab_grants g WHERE g.guid = p.guid AND g.user_id = ?)",
        )
        .bind(user.id)
        .bind(user.id)
        .fetch_one(&pool)
        .await?;
        let rows = sqlx::query(
            "SELECT p.* FROM ab_profiles p WHERE p.owner_id = ? OR EXISTS (SELECT 1 FROM ab_grants g WHERE g.guid = p.guid AND g.user_id = ?) ORDER BY p.created_at LIMIT ? OFFSET ?",
        )
        .bind(user.id)
        .bind(user.id)
        .bind(page_size)
        .bind(offset)
        .fetch_all(&pool)
        .await?;
        (total, rows)
    };
    // Batch-load owner names and the requester's grants once (no per-row queries).
    let unames: std::collections::HashMap<i64, String> = sqlx::query("SELECT id, name FROM users")
        .fetch_all(&pool)
        .await?
        .iter()
        .map(|r| (r.get::<i64, _>("id"), r.get::<String, _>("name")))
        .collect();
    let grants: std::collections::HashMap<String, i64> = if user.is_admin {
        Default::default()
    } else {
        sqlx::query("SELECT guid, rule FROM ab_grants WHERE user_id = ?")
            .bind(user.id)
            .fetch_all(&pool)
            .await?
            .iter()
            .map(|r| (r.get::<String, _>("guid"), r.get::<i64, _>("rule")))
            .collect()
    };
    let mut data = Vec::new();
    for r in rows {
        let guid: String = r.get("guid");
        let owner_id: i64 = r.get("owner_id");
        let rule: i64 = r.get("rule");
        let name: String = r.get("name");
        let note: String = r.get("note");
        let info_str: String = r.get("info");
        let info: Value = serde_json::from_str(&info_str).unwrap_or_else(|_| json!({}));
        let owner = unames.get(&owner_id).cloned().unwrap_or_default();
        let eff_rule = if owner_id == user.id || user.is_admin {
            3.max(rule)
        } else {
            *grants.get(&guid).unwrap_or(&rule)
        };
        data.push(json!({
            "guid": guid,
            "name": name,
            "owner": owner,
            "note": note,
            "info": info,
            "rule": eff_rule,
        }));
    }
    Ok(Json(json!({ "total": total, "data": data })))
}

// ---------------------------------------------------------------------------
// peers / tags of an address book
// ---------------------------------------------------------------------------

pub async fn ab_peers(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    _body: String,
) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    let ab = q.get("ab").cloned().unwrap_or_default();
    let (personal, _rule) = resolve_ab(&pool, &user, &ab).await?;
    let (_current, page_size, offset) = page_bounds(&q);
    let rows = sqlx::query("SELECT * FROM ab_peers WHERE ab_guid = ? ORDER BY id")
        .bind(&ab)
        .fetch_all(&pool)
        .await?;
    let mut data = Vec::new();
    for r in rows {
        data.push(peer_json(&r, personal)?);
    }
    // fuzzy filters used by the official console AB table
    let needle_of = |key: &str| -> Option<String> {
        q.get(key)
            .map(|v| v.trim().trim_matches('%').to_ascii_lowercase())
            .filter(|v| !v.is_empty() && v != "-")
    };
    for (qkey, field) in [
        ("id", "id"),
        ("device_name", "device_name"),
        ("device_username", "device_username"),
        ("alias", "alias"),
        ("note", "note"),
    ] {
        if let Some(needle) = needle_of(qkey) {
            data.retain(|it| {
                it.get(field)
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains(&needle)
            });
        }
    }
    let total = data.len() as i64;
    let page: Vec<Value> = data
        .into_iter()
        .skip(offset.max(0) as usize)
        .take(page_size as usize)
        .collect();
    Ok(Json(json!({ "total": total, "data": page })))
}

pub async fn ab_tags(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    _body: String,
) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    let (_personal, _rule) = resolve_ab(&pool, &user, &guid).await?;
    let rows = sqlx::query("SELECT name, color FROM ab_tags WHERE ab_guid = ? ORDER BY name")
        .bind(&guid)
        .fetch_all(&pool)
        .await?;
    let mut data = Vec::new();
    for r in rows {
        data.push(json!({ "name": r.get::<String, _>("name"), "color": r.get::<i64, _>("color") }));
    }
    Ok(Json(json!(data)))
}

pub async fn ab_peer_add(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    body: String,
) -> ApiResult<StatusCode> {
    let user = auth_user(&pool, &headers).await?;
    let (_personal, rule) = resolve_ab(&pool, &user, &guid).await?;
    ensure_writable(rule)?;
    let v = parse_body(&body);
    let id = sv(&v, "id").trim().to_string();
    if id.is_empty() || id.len() > 253 {
        return Err(ApiError::bad("Invalid ID"));
    }
    let max: i64 = setting(&pool, "max_peer_one_ab").await.unwrap_or_default().parse().unwrap_or(0);
    if max > 0 {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ab_peers WHERE ab_guid = ?").bind(&guid).fetch_one(&pool).await?;
        if count >= max {
            return Err(ApiError::bad("Max number of peers reached"));
        }
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM ab_peers WHERE ab_guid = ? AND id = ?")
        .bind(&guid)
        .bind(&id)
        .fetch_optional(&pool)
        .await?;
    if exists.is_some() {
        return Err(ApiError::bad("Peer already exists"));
    }
    // Fill device info from the payload, falling back to the registered device row
    // (the official console's "import from device list" only sends the id).
    let mut uname = sv(&v, "username");
    let mut host = sv(&v, "hostname");
    let mut platform = sv(&v, "platform");
    if uname.is_empty() && host.is_empty() {
        if let Some(d) = crate::model::device_by_id(&pool, &id).await.ok().flatten() {
            uname = d.username.clone();
            host = d.hostname.clone();
            if platform.is_empty() {
                let os = d.os.to_ascii_lowercase();
                platform = if os.contains("windows") {
                    "Windows".into()
                } else if os.contains("mac") || os.contains("darwin") {
                    "Mac OS".into()
                } else if os.contains("android") {
                    "Android".into()
                } else if os.contains("ios") {
                    "iOS".into()
                } else if os.contains("linux") {
                    "Linux".into()
                } else {
                    String::new()
                };
            }
        }
    }
    sqlx::query(
        "INSERT INTO ab_peers (ab_guid, id, hash, password, alias, note, username, hostname, platform, tags, \
         force_always_relay, rdp_port, rdp_username, login_name, device_group_name, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&guid)
    .bind(&id)
    .bind(sv(&v, "hash"))
    .bind(sv(&v, "password"))
    .bind(sv(&v, "alias"))
    .bind(sv(&v, "note"))
    .bind(&uname)
    .bind(&host)
    .bind(&platform)
    .bind(tags_field(&v))
    .bind({
        let x = sv(&v, "forceAlwaysRelay");
        if x.is_empty() { "false".to_string() } else { x }
    })
    .bind(sv(&v, "rdpPort"))
    .bind(sv(&v, "rdpUsername"))
    .bind(sv(&v, "loginName"))
    .bind(sv(&v, "device_group_name"))
    .bind(now())
    .execute(&pool)
    .await?;
    crate::util::empty_ok()
}

pub async fn ab_peer_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    body: String,
) -> ApiResult<StatusCode> {
    let user = auth_user(&pool, &headers).await?;
    let (_personal, rule) = resolve_ab(&pool, &user, &guid).await?;
    ensure_writable(rule)?;
    let v = parse_body(&body);
    let id = sv(&v, "id");
    if id.is_empty() {
        return Err(ApiError::bad("Invalid ID"));
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM ab_peers WHERE ab_guid = ? AND id = ?")
        .bind(&guid)
        .bind(&id)
        .fetch_optional(&pool)
        .await?;
    if exists.is_none() {
        return Err(ApiError::bad("Peer not found"));
    }
    let str_fields = [
        ("alias", "alias"),
        ("note", "note"),
        ("hash", "hash"),
        ("password", "password"),
        ("username", "username"),
        ("hostname", "hostname"),
        ("platform", "platform"),
        ("forceAlwaysRelay", "force_always_relay"),
        ("rdpPort", "rdp_port"),
        ("rdpUsername", "rdp_username"),
        ("loginName", "login_name"),
        ("device_group_name", "device_group_name"),
    ];
    for (jkey, col) in str_fields {
        if let Some(val) = v.get(jkey) {
            let s = match val {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            sqlx::query(&format!("UPDATE ab_peers SET {col} = ?, updated_at = ? WHERE ab_guid = ? AND id = ?"))
                .bind(s)
                .bind(now())
                .bind(&guid)
                .bind(&id)
                .execute(&pool)
                .await?;
        }
    }
    if v.get("tags").is_some() {
        sqlx::query("UPDATE ab_peers SET tags = ?, updated_at = ? WHERE ab_guid = ? AND id = ?")
            .bind(tags_field(&v))
            .bind(now())
            .bind(&guid)
            .bind(&id)
            .execute(&pool)
            .await?;
    }
    crate::util::empty_ok()
}

pub async fn ab_peer_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    body: String,
) -> ApiResult<StatusCode> {
    let user = auth_user(&pool, &headers).await?;
    let (_personal, rule) = resolve_ab(&pool, &user, &guid).await?;
    ensure_writable(rule)?;
    let v = parse_body(&body);
    if let Value::Array(ids) = v {
        for id in ids {
            if let Some(id) = id.as_str() {
                // Move the peer row into the recycle bin (restorable from the console).
                if let Some(row) = sqlx::query("SELECT * FROM ab_peers WHERE ab_guid = ? AND id = ?")
                    .bind(&guid)
                    .bind(id)
                    .fetch_optional(&pool)
                    .await?
                {
                    let mut m = serde_json::Map::new();
                    for col in [
                        "id", "hash", "password", "alias", "note", "username", "hostname", "platform",
                        "tags", "force_always_relay", "rdp_port", "rdp_username", "login_name",
                        "device_group_name",
                    ] {
                        let val: String = row.try_get(col).unwrap_or_default();
                        m.insert(col.to_string(), json!(val));
                    }
                    let same: Option<i64> = row.try_get("same_server").unwrap_or(None);
                    if let Some(s) = same {
                        m.insert("same_server".into(), json!(s));
                    }
                    sqlx::query("INSERT INTO ab_bin (ab_guid, peer_id, data, deleted_at) VALUES (?, ?, ?, ?)")
                        .bind(&guid)
                        .bind(id)
                        .bind(Value::Object(m).to_string())
                        .bind(now())
                        .execute(&pool)
                        .await?;
                }
                sqlx::query("DELETE FROM ab_peers WHERE ab_guid = ? AND id = ?")
                    .bind(&guid)
                    .bind(id)
                    .execute(&pool)
                    .await?;
            }
        }
    } else {
        return Err(ApiError::bad("Expected array of ids"));
    }
    crate::util::empty_ok()
}

pub async fn ab_tag_add(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    body: String,
) -> ApiResult<StatusCode> {
    let user = auth_user(&pool, &headers).await?;
    let (_personal, rule) = resolve_ab(&pool, &user, &guid).await?;
    ensure_writable(rule)?;
    let v = parse_body(&body);
    let name = sv(&v, "name");
    if name.is_empty() {
        return Err(ApiError::bad("Tag name is empty"));
    }
    let color = v.get("color").and_then(|c| c.as_i64()).unwrap_or(0);
    sqlx::query("INSERT INTO ab_tags (ab_guid, name, color) VALUES (?, ?, ?) ON CONFLICT(ab_guid, name) DO UPDATE SET color = excluded.color")
        .bind(&guid)
        .bind(&name)
        .bind(color)
        .execute(&pool)
        .await?;
    crate::util::empty_ok()
}

pub async fn ab_tag_rename(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    body: String,
) -> ApiResult<StatusCode> {
    let user = auth_user(&pool, &headers).await?;
    let (_personal, rule) = resolve_ab(&pool, &user, &guid).await?;
    ensure_writable(rule)?;
    let v = parse_body(&body);
    let old = sv(&v, "old");
    let new = sv(&v, "new");
    if old.is_empty() || new.is_empty() {
        return Err(ApiError::bad("Tag name is empty"));
    }
    sqlx::query("UPDATE ab_tags SET name = ? WHERE ab_guid = ? AND name = ?")
        .bind(&new)
        .bind(&guid)
        .bind(&old)
        .execute(&pool)
        .await?;
    // Rewrite tags arrays of peers in this AB.
    let rows = sqlx::query("SELECT id, tags FROM ab_peers WHERE ab_guid = ?")
        .bind(&guid)
        .fetch_all(&pool)
        .await?;
    for r in rows {
        let id: String = r.get("id");
        let tags_str: String = r.get("tags");
        if let Ok(Value::Array(mut arr)) = serde_json::from_str::<Value>(&tags_str) {
            let mut changed = false;
            for t in arr.iter_mut() {
                if t.as_str() == Some(old.as_str()) {
                    *t = json!(new);
                    changed = true;
                }
            }
            if changed {
                sqlx::query("UPDATE ab_peers SET tags = ?, updated_at = ? WHERE ab_guid = ? AND id = ?")
                    .bind(Value::Array(arr).to_string())
                    .bind(now())
                    .bind(&guid)
                    .bind(&id)
                    .execute(&pool)
                    .await?;
            }
        }
    }
    crate::util::empty_ok()
}

pub async fn ab_tag_update(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    body: String,
) -> ApiResult<StatusCode> {
    let user = auth_user(&pool, &headers).await?;
    let (_personal, rule) = resolve_ab(&pool, &user, &guid).await?;
    ensure_writable(rule)?;
    let v = parse_body(&body);
    let name = sv(&v, "name");
    let color = v.get("color").and_then(|c| c.as_i64()).unwrap_or(0);
    sqlx::query("UPDATE ab_tags SET color = ? WHERE ab_guid = ? AND name = ?")
        .bind(color)
        .bind(&guid)
        .bind(&name)
        .execute(&pool)
        .await?;
    crate::util::empty_ok()
}

pub async fn ab_tag_delete(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(guid): Path<String>,
    body: String,
) -> ApiResult<StatusCode> {
    let user = auth_user(&pool, &headers).await?;
    let (_personal, rule) = resolve_ab(&pool, &user, &guid).await?;
    ensure_writable(rule)?;
    let v = parse_body(&body);
    if let Value::Array(names) = v {
        let deleted: Vec<String> = names.iter().filter_map(|n| n.as_str().map(|s| s.to_string())).collect();
        for name in &deleted {
            sqlx::query("DELETE FROM ab_tags WHERE ab_guid = ? AND name = ?")
                .bind(&guid)
                .bind(name)
                .execute(&pool)
                .await?;
        }
        // Remove deleted tag names from peers' tag arrays.
        if !deleted.is_empty() {
            let rows = sqlx::query("SELECT id, tags FROM ab_peers WHERE ab_guid = ?")
                .bind(&guid)
                .fetch_all(&pool)
                .await?;
            for r in rows {
                let id: String = r.get("id");
                let tags_str: String = r.get("tags");
                if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&tags_str) {
                    let filtered: Vec<Value> = arr
                        .into_iter()
                        .filter(|t| t.as_str().map(|s| !deleted.iter().any(|d| d == s)).unwrap_or(true))
                        .collect();
                    sqlx::query("UPDATE ab_peers SET tags = ?, updated_at = ? WHERE ab_guid = ? AND id = ?")
                        .bind(Value::Array(filtered).to_string())
                        .bind(now())
                        .bind(&guid)
                        .bind(&id)
                        .execute(&pool)
                        .await?;
                }
            }
        }
    }
    crate::util::empty_ok()
}

// ---------------------------------------------------------------------------
// Legacy single address book: GET /api/ab, POST /api/ab, POST /api/ab/get
// ---------------------------------------------------------------------------

async fn legacy_ab_value(pool: &SqlitePool, guid: &str) -> ApiResult<Value> {
    let rows = sqlx::query("SELECT * FROM ab_peers WHERE ab_guid = ? ORDER BY id")
        .bind(guid)
        .fetch_all(pool)
        .await?;
    let mut peers = Vec::new();
    for r in rows {
        let tags_str: String = r.get("tags");
        let tags: Value = serde_json::from_str(&tags_str).unwrap_or_else(|_| json!([]));
        peers.push(json!({
            "id": r.get::<String, _>("id"),
            "username": r.get::<String, _>("username"),
            "hostname": r.get::<String, _>("hostname"),
            "platform": r.get::<String, _>("platform"),
            "alias": r.get::<String, _>("alias"),
            "tags": tags,
            "hash": r.get::<String, _>("hash"),
        }));
    }
    let tag_rows = sqlx::query("SELECT name, color FROM ab_tags WHERE ab_guid = ? ORDER BY name")
        .bind(guid)
        .fetch_all(pool)
        .await?;
    let mut tag_names = Vec::new();
    let mut tag_colors = serde_json::Map::new();
    for r in tag_rows {
        let n: String = r.get("name");
        tag_names.push(json!(n));
        tag_colors.insert(n, json!(r.get::<i64, _>("color")));
    }
    let inner = json!({
        "tags": tag_names,
        "peers": peers,
        "tag_colors": Value::String(Value::Object(tag_colors).to_string()),
    });
    Ok(json!({
        "data": Value::String(inner.to_string()),
        "licensed_devices": 0,
    }))
}

pub async fn legacy_ab_get(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    let guid = personal_guid(&pool, user.id).await?;
    Ok(Json(legacy_ab_value(&pool, &guid).await?))
}

pub async fn legacy_ab_get_post(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    _body: String,
) -> ApiResult<Json<Value>> {
    legacy_ab_get(State(pool), headers).await
}

pub async fn legacy_ab_post(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    let v = parse_body(&body);
    let data_str = sv(&v, "data");
    let inner: Value = if data_str.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&data_str).unwrap_or_else(|_| json!({}))
    };
    let guid = personal_guid(&pool, user.id).await?;
    // Replace the personal AB wholesale (legacy push semantics).
    sqlx::query("DELETE FROM ab_peers WHERE ab_guid = ?").bind(&guid).execute(&pool).await?;
    sqlx::query("DELETE FROM ab_tags WHERE ab_guid = ?").bind(&guid).execute(&pool).await?;
    let now_t = now();
    if let Some(Value::Array(peers)) = inner.get("peers") {
        for p in peers {
            let id = sv(p, "id");
            if id.is_empty() || id.len() > 253 {
                continue;
            }
            let tags = match p.get("tags") {
                Some(Value::Array(_)) => p["tags"].to_string(),
                _ => "[]".to_string(),
            };
            sqlx::query(
                "INSERT OR REPLACE INTO ab_peers (ab_guid, id, hash, alias, tags, username, hostname, platform, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&guid)
            .bind(&id)
            .bind(sv(p, "hash"))
            .bind(sv(p, "alias"))
            .bind(tags)
            .bind(sv(p, "username"))
            .bind(sv(p, "hostname"))
            .bind(sv(p, "platform"))
            .bind(now_t)
            .execute(&pool)
            .await?;
        }
    }
    let tag_colors: Value = {
        let tc = sv(&inner, "tag_colors");
        if tc.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&tc).unwrap_or_else(|_| json!({}))
        }
    };
    if let Some(Value::Array(tags)) = inner.get("tags") {
        for t in tags {
            let name = t.as_str().unwrap_or_default().to_string();
            if name.is_empty() {
                continue;
            }
            let color = tag_colors.get(&name).and_then(|c| c.as_i64()).unwrap_or(0);
            sqlx::query("INSERT OR REPLACE INTO ab_tags (ab_guid, name, color) VALUES (?, ?, ?)")
                .bind(&guid)
                .bind(&name)
                .bind(color)
                .execute(&pool)
                .await?;
        }
    }
    Ok(Json(Value::Null))
}

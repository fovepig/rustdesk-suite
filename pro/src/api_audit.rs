//! Audit API: controlled-side event POSTs (no auth, empty-body success, nonce dedupe) and
//! controlling-side active-session query + note update (Bearer).
use crate::auth::auth_user;
use crate::util::{new_guid, now, parse_body, si, sv, ApiError, ApiResult};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

fn session_id_str(v: &Value) -> String {
    match v.get("session_id") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// True when this nonce was already processed (dedup window cleanup runs in the background task).
async fn nonce_exists(pool: &SqlitePool, nonce: &str) -> Result<bool, sqlx::Error> {
    if nonce.is_empty() {
        return Ok(false);
    }
    let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM audit_nonces WHERE nonce = ?")
        .bind(nonce)
        .fetch_optional(pool)
        .await?;
    Ok(exists.is_some())
}

/// Record the nonce only after the audit row was stored, so a failed insert can be retried.
async fn nonce_mark(pool: &SqlitePool, nonce: &str) -> Result<(), sqlx::Error> {
    if nonce.is_empty() {
        return Ok(());
    }
    sqlx::query("INSERT OR REPLACE INTO audit_nonces (nonce, ts) VALUES (?, ?)")
        .bind(nonce)
        .bind(now())
        .execute(pool)
        .await?;
    Ok(())
}

async fn owner_of(pool: &SqlitePool, device_id: &str) -> Option<i64> {
    if device_id.is_empty() {
        return None;
    }
    sqlx::query_scalar::<_, Option<i64>>("SELECT user_id FROM devices WHERE id = ?")
        .bind(device_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .flatten()
}

/// POST /api/audit/conn
pub async fn audit_conn(State(pool): State<SqlitePool>, body: String) -> ApiResult<StatusCode> {
    let v = parse_body(&body);
    let nonce = sv(&v, "nonce");
    if nonce_exists(&pool, &nonce).await? {
        return crate::util::empty_ok();
    }
    let t = now();
    let device_id = sv(&v, "id");
    let session_id = session_id_str(&v);
    let conn_id = si(&v, "conn_id");
    let action = sv(&v, "action");
    let ip = sv(&v, "ip");
    let note = sv(&v, "note");
    let user_id = owner_of(&pool, &device_id).await;

    let peer_arr = v.get("peer").and_then(|p| p.as_array());
    let peer_id = peer_arr.and_then(|a| a.first()).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let peer_name = peer_arr.and_then(|a| a.get(1)).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let conn_type = si(&v, "type");

    // Find the audit guid of this session (created on action=new).
    let existing_guid: Option<String> = if !session_id.is_empty() && !device_id.is_empty() {
        sqlx::query_scalar::<_, String>(
            "SELECT guid FROM audits WHERE kind = 'conn' AND action = 'new' AND device_id = ? AND session_id = ? ORDER BY id DESC LIMIT 1",
        )
        .bind(&device_id)
        .bind(&session_id)
        .fetch_optional(&pool)
        .await?
    } else {
        None
    };

    match action.as_str() {
        "new" => {
            let guid = new_guid();
            sqlx::query(
                "INSERT INTO audits (guid, ts, kind, device_id, peer_id, peer_name, conn_id, session_id, action, typ, ip, note, data, nonce, user_id) \
                 VALUES (?, ?, 'conn', ?, '', '', ?, ?, 'new', ?, ?, ?, ?, ?, ?)",
            )
            .bind(&guid)
            .bind(t)
            .bind(&device_id)
            .bind(conn_id)
            .bind(&session_id)
            .bind(conn_type)
            .bind(&ip)
            .bind(&note)
            .bind(&body)
            .bind(&nonce)
            .bind(user_id)
            .execute(&pool)
            .await?;
        }
        "close" => {
            if let Some(guid) = &existing_guid {
                sqlx::query("UPDATE audits SET ended = 1 WHERE guid = ?")
                    .bind(guid)
                    .execute(&pool)
                    .await?;
            }
            sqlx::query(
                "INSERT INTO audits (guid, ts, kind, device_id, peer_id, peer_name, conn_id, session_id, action, typ, ip, note, data, nonce, user_id) \
                 VALUES (?, ?, 'conn', ?, ?, ?, ?, ?, 'close', ?, ?, ?, ?, ?, ?)",
            )
            .bind(existing_guid.clone().unwrap_or_else(new_guid))
            .bind(t)
            .bind(&device_id)
            .bind(&peer_id)
            .bind(&peer_name)
            .bind(conn_id)
            .bind(&session_id)
            .bind(conn_type)
            .bind(&ip)
            .bind(&note)
            .bind(&body)
            .bind(&nonce)
            .bind(user_id)
            .execute(&pool)
            .await?;
        }
        "" if v.get("peer").is_some() => {
            // Authorization event: enrich the session record.
            if let Some(guid) = &existing_guid {
                sqlx::query("UPDATE audits SET peer_id = ?, peer_name = ?, typ = ?, data = ? WHERE guid = ?")
                    .bind(&peer_id)
                    .bind(&peer_name)
                    .bind(conn_type)
                    .bind(&body)
                    .bind(guid)
                    .execute(&pool)
                    .await?;
            } else {
                sqlx::query(
                    "INSERT INTO audits (guid, ts, kind, device_id, peer_id, peer_name, conn_id, session_id, action, typ, ip, note, data, nonce, user_id) \
                     VALUES (?, ?, 'conn', ?, ?, ?, ?, ?, 'auth', ?, ?, ?, ?, ?, ?)",
                )
                .bind(new_guid())
                .bind(t)
                .bind(&device_id)
                .bind(&peer_id)
                .bind(&peer_name)
                .bind(conn_id)
                .bind(&session_id)
                .bind(conn_type)
                .bind(&ip)
                .bind(&note)
                .bind(&body)
                .bind(&nonce)
                .bind(user_id)
                .execute(&pool)
                .await?;
            }
        }
        _ => {
            // Note posts and anything else: store as an event row (optionally attach note to session).
            if !note.is_empty() {
                if let Some(guid) = &existing_guid {
                    sqlx::query("UPDATE audits SET note = ? WHERE guid = ?")
                        .bind(&note)
                        .bind(guid)
                        .execute(&pool)
                        .await?;
                }
            }
            sqlx::query(
                "INSERT INTO audits (guid, ts, kind, device_id, peer_id, peer_name, conn_id, session_id, action, typ, ip, note, data, nonce, user_id) \
                 VALUES (?, ?, 'conn', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(existing_guid.clone().unwrap_or_else(new_guid))
            .bind(t)
            .bind(&device_id)
            .bind(&peer_id)
            .bind(&peer_name)
            .bind(conn_id)
            .bind(&session_id)
            .bind(if action.is_empty() { "event".to_string() } else { action.clone() })
            .bind(conn_type)
            .bind(&ip)
            .bind(&note)
            .bind(&body)
            .bind(&nonce)
            .bind(user_id)
            .execute(&pool)
            .await?;
        }
    }
    nonce_mark(&pool, &nonce).await?;
    crate::util::empty_ok()
}

/// POST /api/audit/file
pub async fn audit_file(State(pool): State<SqlitePool>, body: String) -> ApiResult<StatusCode> {
    let v = parse_body(&body);
    let nonce = sv(&v, "nonce");
    if nonce_exists(&pool, &nonce).await? {
        return crate::util::empty_ok();
    }
    let device_id = sv(&v, "id");
    let peer_id = sv(&v, "peer_id");
    let typ = si(&v, "type");
    let user_id = owner_of(&pool, &device_id).await;
    let ip = v
        .get("info")
        .and_then(|s| s.as_str())
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .and_then(|i| i.get("ip").and_then(|x| x.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    sqlx::query(
        "INSERT INTO audits (guid, ts, kind, device_id, peer_id, conn_id, action, typ, ip, data, nonce, user_id) \
         VALUES (?, ?, 'file', ?, ?, ?, 'file', ?, ?, ?, ?, ?)",
    )
    .bind(new_guid())
    .bind(now())
    .bind(&device_id)
    .bind(&peer_id)
    .bind(si(&v, "conn_id"))
    .bind(typ)
    .bind(&ip)
    .bind(&body)
    .bind(&nonce)
    .bind(user_id)
    .execute(&pool)
    .await?;
    nonce_mark(&pool, &nonce).await?;
    crate::util::empty_ok()
}

/// POST /api/audit/alarm
pub async fn audit_alarm(State(pool): State<SqlitePool>, body: String) -> ApiResult<StatusCode> {
    let v = parse_body(&body);
    let nonce = sv(&v, "nonce");
    if nonce_exists(&pool, &nonce).await? {
        return crate::util::empty_ok();
    }
    let device_id = sv(&v, "id");
    let typ = si(&v, "typ");
    let user_id = owner_of(&pool, &device_id).await;
    sqlx::query(
        "INSERT INTO audits (guid, ts, kind, device_id, conn_id, action, typ, data, nonce, user_id) \
         VALUES (?, ?, 'alarm', ?, ?, 'alarm', ?, ?, ?, ?)",
    )
    .bind(new_guid())
    .bind(now())
    .bind(&device_id)
    .bind(si(&v, "conn_id"))
    .bind(typ)
    .bind(&body)
    .bind(&nonce)
    .bind(user_id)
    .execute(&pool)
    .await?;
    nonce_mark(&pool, &nonce).await?;
    crate::util::empty_ok()
}

/// GET /api/audit/conn/active?id=<peer id>&session_id=<sess>&conn_type=<n> -> JSON string guid | null
pub async fn audit_conn_active(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let _user = auth_user(&pool, &headers).await?;
    let id = q.get("id").cloned().unwrap_or_default();
    let session_id = q.get("session_id").cloned().unwrap_or_default();
    let guid: Option<String> = sqlx::query_scalar(
        "SELECT guid FROM audits WHERE kind = 'conn' AND action = 'new' AND device_id = ? AND session_id = ? AND ended = 0 ORDER BY id DESC LIMIT 1",
    )
    .bind(&id)
    .bind(&session_id)
    .fetch_optional(&pool)
    .await?;
    match guid {
        Some(g) => Ok(Json(Value::String(g))),
        None => Ok(Json(Value::Null)),
    }
}

/// PUT /api/audit  {guid, note}
pub async fn audit_update_note(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    let _user = auth_user(&pool, &headers).await?;
    let v = parse_body(&body);
    let guid = sv(&v, "guid");
    let note = sv(&v, "note");
    if guid.is_empty() {
        return Err(ApiError::bad("missing guid"));
    }
    sqlx::query("UPDATE audits SET note = ? WHERE guid = ?")
        .bind(&note)
        .bind(&guid)
        .execute(&pool)
        .await?;
    Ok(Json(json!({})))
}

/// GET /api/audit/{typ} (typ: conn | file | alarm | login)
pub async fn audit_list(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Path(typ): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    if !user.is_admin
        && !crate::auth::has_scope(&pool, &user, "audits").await
        && crate::model::setting_bool(&pool, "only_admin_access_logs", false).await
    {
        return Err(ApiError::forbidden("Access denied"));
    }
    let (_c, page_size, offset) = crate::util::page_bounds(&q);
    let kind = if typ == "conn/active" { "conn".to_string() } else { typ };
    let (total, rows) = if user.is_admin {
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audits WHERE kind = ?")
            .bind(&kind)
            .fetch_one(&pool)
            .await?;
        let rows = sqlx::query("SELECT * FROM audits WHERE kind = ? ORDER BY id DESC LIMIT ? OFFSET ?")
            .bind(&kind)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&pool)
            .await?;
        (total, rows)
    } else {
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audits WHERE kind = ? AND user_id = ?")
            .bind(&kind)
            .bind(user.id)
            .fetch_one(&pool)
            .await?;
        let rows = sqlx::query("SELECT * FROM audits WHERE kind = ? AND user_id = ? ORDER BY id DESC LIMIT ? OFFSET ?")
            .bind(&kind)
            .bind(user.id)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&pool)
            .await?;
        (total, rows)
    };
    let data: Vec<Value> = rows.iter().map(audit_row_json).collect();
    Ok(Json(json!({"total": total, "data": data})))
}

pub fn audit_row_json(r: &sqlx::sqlite::SqliteRow) -> Value {
    let data_str: String = r.get("data");
    let data: Value = serde_json::from_str(&data_str).unwrap_or(Value::Null);
    json!({
        "id": r.get::<i64, _>("id"),
        "guid": r.get::<String, _>("guid"),
        "time": r.get::<i64, _>("ts"),
        "kind": r.get::<String, _>("kind"),
        "device_id": r.get::<String, _>("device_id"),
        "peer_id": r.get::<String, _>("peer_id"),
        "peer_name": r.get::<String, _>("peer_name"),
        "conn_id": r.get::<i64, _>("conn_id"),
        "session_id": r.get::<String, _>("session_id"),
        "action": r.get::<String, _>("action"),
        "typ": r.get::<i64, _>("typ"),
        "ip": r.get::<String, _>("ip"),
        "note": r.get::<String, _>("note"),
        "ended": r.get::<i64, _>("ended"),
        "user_id": r.get::<Option<i64>, _>("user_id"),
        "data": data,
    })
}

/// GET /api/audit/conn | /api/audit/file | /api/audit/alarm (same as /api/audit/{typ} but on the
/// static paths that are also POST endpoints, so axum's static-vs-param routing stays happy).
pub async fn audit_list_conn(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    audit_list(State(pool), headers, Path("conn".to_string()), Query(q)).await
}
pub async fn audit_list_file(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    audit_list(State(pool), headers, Path("file".to_string()), Query(q)).await
}
pub async fn audit_list_alarm(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    audit_list(State(pool), headers, Path("alarm".to_string()), Query(q)).await
}

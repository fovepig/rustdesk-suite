//! Device deployment / assignment via server API token: /api/devices/deploy, /api/devices/cli
use crate::auth::check_api_or_admin;
use crate::model::{device_by_id, user_by_name, User};
use crate::util::{now, parse_body, sv, ApiError, ApiResult};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use sqlx::SqlitePool;

/// POST /api/devices/deploy  {id, uuid, pk}  -> {"result": "OK" | ...}
pub async fn deploy(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    check_api_or_admin(&pool, &headers).await?;
    let v = parse_body(&body);
    let id = sv(&v, "id").trim().to_string();
    let uuid = sv(&v, "uuid");
    let pk = sv(&v, "pk");
    if id.len() < 6 || id.len() > 253 || id.contains(' ') {
        return Ok(Json(json!({"result": "INVALID_INPUT"})));
    }
    let t = now();
    match device_by_id(&pool, &id).await? {
        Some(d) => {
            if d.deployed && !d.uuid.is_empty() && !uuid.is_empty() && d.uuid != uuid {
                return Ok(Json(json!({"result": "ID_TAKEN"})));
            }
            sqlx::query(
                "UPDATE devices SET deployed = 1, uuid = CASE WHEN ? <> '' THEN ? ELSE uuid END, pk = CASE WHEN ? <> '' THEN ? ELSE pk END, updated_at = ? WHERE id = ?",
            )
            .bind(&uuid)
            .bind(&uuid)
            .bind(&pk)
            .bind(&pk)
            .bind(t)
            .bind(&id)
            .execute(&pool)
            .await?;
        }
        None => {
            sqlx::query(
                "INSERT INTO devices (id, uuid, pk, deployed, created_at, updated_at) VALUES (?, ?, ?, 1, ?, ?)",
            )
            .bind(&id)
            .bind(&uuid)
            .bind(&pk)
            .bind(t)
            .bind(t)
            .execute(&pool)
            .await?;
        }
    }
    Ok(Json(json!({"result": "OK"})))
}

/// Resolve or create an address book by name for the CLI assign flow.
async fn resolve_ab_by_name(pool: &SqlitePool, name: &str, owner: Option<&User>) -> ApiResult<String> {
    if let Some(guid) = sqlx::query_scalar::<_, String>("SELECT guid FROM ab_profiles WHERE name = ?")
        .bind(name)
        .fetch_optional(pool)
        .await?
    {
        return Ok(guid);
    }
    // Fall back to the owner's personal AB when a bound user exists.
    if let Some(u) = owner {
        return crate::api_ab::personal_guid(pool, u.id).await.map_err(Into::into);
    }
    // Otherwise create a shared profile with that name.
    let guid = crate::util::new_guid();
    sqlx::query("INSERT INTO ab_profiles (guid, name, owner_id, created_at) VALUES (?, ?, 0, ?)")
        .bind(&guid)
        .bind(name)
        .bind(now())
        .execute(pool)
        .await?;
    Ok(guid)
}

/// POST /api/devices/cli
pub async fn cli(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<StatusCode> {
    if let Err(e) = check_api_or_admin(&pool, &headers).await {
        return Err(e);
    }
    cli_inner(&pool, &body).await
}

async fn cli_inner(pool: &SqlitePool, body: &str) -> ApiResult<StatusCode> {
    let v = parse_body(body);
    let id = sv(&v, "id").trim().to_string();
    if id.is_empty() || id.len() > 253 {
        return Err(ApiError::bad("Invalid ID"));
    }
    let uuid = sv(&v, "uuid");
    let t = now();
    // Mirror /api/devices/deploy: once deployed, a different uuid must not take this id.
    if let Some(d) = device_by_id(pool, &id).await? {
        if d.deployed && !d.uuid.is_empty() && !uuid.is_empty() && d.uuid != uuid {
            return Err(ApiError::bad("ID_TAKEN: id is already used by another device"));
        }
    }
    // Ensure the device row exists; --assign also counts as deployment.
    if device_by_id(pool, &id).await?.is_none() {
        sqlx::query("INSERT INTO devices (id, uuid, deployed, created_at, updated_at) VALUES (?, ?, 1, ?, ?)")
            .bind(&id)
            .bind(&uuid)
            .bind(t)
            .bind(t)
            .execute(pool)
            .await?;
    } else {
        sqlx::query("UPDATE devices SET deployed = 1, uuid = CASE WHEN ? <> '' THEN ? ELSE uuid END, updated_at = ? WHERE id = ?")
            .bind(&uuid)
            .bind(&uuid)
            .bind(t)
            .bind(&id)
            .execute(pool)
            .await?;
    }

    // user_name -> bind device to user
    let mut bound_user: Option<User> = None;
    let user_name = sv(&v, "user_name");
    if !user_name.is_empty() {
        let u = user_by_name(pool, &user_name)
            .await?
            .ok_or_else(|| ApiError::bad(format!("User {user_name} not found")))?;
        sqlx::query("UPDATE devices SET user_id = ?, updated_at = ? WHERE id = ?")
            .bind(u.id)
            .bind(t)
            .bind(&id)
            .execute(pool)
            .await?;
        bound_user = Some(u);
    }
    // strategy_name
    let strategy_name = sv(&v, "strategy_name");
    if !strategy_name.is_empty() {
        let sid: i64 = sqlx::query_scalar("SELECT id FROM strategies WHERE name = ?")
            .bind(&strategy_name)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| ApiError::bad(format!("Strategy {strategy_name} not found")))?;
        sqlx::query("UPDATE devices SET strategy_id = ?, updated_at = ? WHERE id = ?")
            .bind(sid)
            .bind(t)
            .bind(&id)
            .execute(pool)
            .await?;
    }
    // device_group_name
    let gname = sv(&v, "device_group_name");
    if !gname.is_empty() {
        let gid = crate::api_sync::ensure_group(pool, &gname).await?;
        sqlx::query("UPDATE devices SET device_group_id = ?, updated_at = ? WHERE id = ?")
            .bind(gid)
            .bind(t)
            .bind(&id)
            .execute(pool)
            .await?;
    }
    // note / device_username / device_name
    let note = sv(&v, "note");
    if !note.is_empty() {
        sqlx::query("UPDATE devices SET note = ?, updated_at = ? WHERE id = ?")
            .bind(&note)
            .bind(t)
            .bind(&id)
            .execute(pool)
            .await?;
    }
    let duser = sv(&v, "device_username");
    if !duser.is_empty() {
        sqlx::query("UPDATE devices SET username = ?, updated_at = ? WHERE id = ?")
            .bind(&duser)
            .bind(t)
            .bind(&id)
            .execute(pool)
            .await?;
    }
    let dname = sv(&v, "device_name");
    if !dname.is_empty() {
        sqlx::query("UPDATE devices SET hostname = ?, updated_at = ? WHERE id = ?")
            .bind(&dname)
            .bind(t)
            .bind(&id)
            .execute(pool)
            .await?;
    }
    // address book assignment
    let ab_name = sv(&v, "address_book_name");
    if !ab_name.is_empty() {
        let owner = match &bound_user {
            Some(u) => Some(u.clone()),
            None => {
                let uid: Option<i64> = sqlx::query_scalar("SELECT user_id FROM devices WHERE id = ?")
                    .bind(&id)
                    .fetch_optional(pool)
                    .await?
                    .flatten();
                match uid {
                    Some(uid) => crate::model::user_by_id(pool, uid).await?,
                    None => None,
                }
            }
        };
        let guid = resolve_ab_by_name(pool, &ab_name, owner.as_ref()).await?;
        let tag = sv(&v, "address_book_tag");
        let tags = if tag.is_empty() { json!([]) } else { json!([tag]) };
        let dev = device_by_id(pool, &id).await?.unwrap_or_default();
        sqlx::query(
            "INSERT INTO ab_peers (ab_guid, id, alias, note, password, tags, hostname, username, platform, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(ab_guid, id) DO UPDATE SET alias = CASE WHEN excluded.alias <> '' THEN excluded.alias ELSE alias END, \
               note = CASE WHEN excluded.note <> '' THEN excluded.note ELSE note END, updated_at = excluded.updated_at",
        )
        .bind(&guid)
        .bind(&id)
        .bind(sv(&v, "address_book_alias"))
        .bind(sv(&v, "address_book_note"))
        .bind(sv(&v, "address_book_password"))
        .bind(tags.to_string())
        .bind(&dev.hostname)
        .bind(&dev.username)
        .bind(&dev.os)
        .bind(t)
        .execute(pool)
        .await?;
    }
    crate::util::empty_ok()
}

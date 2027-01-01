//! "Accessible devices" panel: GET /api/users, /api/peers, /api/device-group/accessible
use crate::auth::auth_user;
use crate::model::{device_by_id, group_name, user_name_by_id};
use crate::util::{page_bounds, ApiError, ApiResult};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

pub async fn users(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    if crate::model::setting_bool(&pool, "disable_read_accessible", false).await {
        return Err(ApiError::bad("Retrieving accessible devices is disabled."));
    }
    let (_c, page_size, offset) = page_bounds(&q);
    let status_filter: Option<i64> = q.get("status").and_then(|s| s.parse().ok());
    let (total, rows) = if crate::auth::has_scope(&pool, &user, "devices").await {
        let (total, rows) = match status_filter {
            Some(st) => {
                let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE status = ?")
                    .bind(st)
                    .fetch_one(&pool)
                    .await?;
                let rows = sqlx::query("SELECT * FROM users WHERE status = ? ORDER BY id LIMIT ? OFFSET ?")
                    .bind(st)
                    .bind(page_size)
                    .bind(offset)
                    .fetch_all(&pool)
                    .await?;
                (total, rows)
            }
            None => {
                let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(&pool).await?;
                let rows = sqlx::query("SELECT * FROM users ORDER BY id LIMIT ? OFFSET ?")
                    .bind(page_size)
                    .bind(offset)
                    .fetch_all(&pool)
                    .await?;
                (total, rows)
            }
        };
        (total, rows)
    } else {
        // Normal users can only see themselves.
        let ok_status = status_filter.map(|s| s == user.status).unwrap_or(true);
        if ok_status && offset == 0 {
            let row = sqlx::query("SELECT * FROM users WHERE id = ?").bind(user.id).fetch_optional(&pool).await?;
            match row {
                Some(r) => (1, vec![r]),
                None => (0, vec![]),
            }
        } else {
            (0, vec![])
        }
    };
    let mut data = Vec::new();
    for r in rows {
        if let Ok(u) = crate::model::User::from_row(&r) {
            data.push(u.payload());
        }
    }
    Ok(Json(json!({ "total": total, "data": data })))
}

pub async fn peers(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    if crate::model::setting_bool(&pool, "disable_read_accessible", false).await {
        return Err(ApiError::bad("Retrieving accessible devices is disabled."));
    }
    let (_c, page_size, offset) = page_bounds(&q);
    let (total, rows) = if crate::auth::has_scope(&pool, &user, "devices").await {
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices").fetch_one(&pool).await?;
        let rows = sqlx::query("SELECT * FROM devices ORDER BY id LIMIT ? OFFSET ?")
            .bind(page_size)
            .bind(offset)
            .fetch_all(&pool)
            .await?;
        (total, rows)
    } else {
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices WHERE user_id = ?")
            .bind(user.id)
            .fetch_one(&pool)
            .await?;
        let rows = sqlx::query("SELECT * FROM devices WHERE user_id = ? ORDER BY id LIMIT ? OFFSET ?")
            .bind(user.id)
            .bind(page_size)
            .bind(offset)
            .fetch_all(&pool)
            .await?;
        (total, rows)
    };
    let mut data = Vec::new();
    for r in rows {
        let d = match crate::model::Device::from_row(&r) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let owner_name = user_name_by_id(&pool, d.user_id).await.unwrap_or_default();
        let owner_display = match d.user_id {
            Some(uid) => crate::model::user_by_id(&pool, uid)
                .await
                .ok()
                .flatten()
                .map(|u| if u.display_name.is_empty() { u.name } else { u.display_name })
                .unwrap_or_default(),
            None => String::new(),
        };
        let gname = group_name(&pool, d.device_group_id).await.unwrap_or_default();
        data.push(json!({
            "id": d.id,
            "info": d.peer_info(),
            "status": 1,
            "user": owner_display,
            "user_name": owner_name,
            "device_group_name": gname,
            "note": d.note,
        }));
    }
    Ok(Json(json!({ "total": total, "data": data })))
}

pub async fn device_group_accessible(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    if crate::model::setting_bool(&pool, "disable_read_accessible", false).await {
        return Err(ApiError::bad("Retrieving accessible devices is disabled."));
    }
    let (_c, page_size, offset) = page_bounds(&q);
    let (total, rows) = if crate::auth::has_scope(&pool, &user, "groups").await {
        let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM device_groups").fetch_one(&pool).await?;
        let rows = sqlx::query("SELECT id, name FROM device_groups ORDER BY id LIMIT ? OFFSET ?")
            .bind(page_size)
            .bind(offset)
            .fetch_all(&pool)
            .await?;
        (total, rows)
    } else {
        let total: i64 = sqlx::query_scalar(
            "SELECT COUNT(DISTINCT g.id) FROM device_groups g JOIN devices d ON d.device_group_id = g.id WHERE d.user_id = ?",
        )
        .bind(user.id)
        .fetch_one(&pool)
        .await?;
        let rows = sqlx::query(
            "SELECT DISTINCT g.id, g.name FROM device_groups g JOIN devices d ON d.device_group_id = g.id WHERE d.user_id = ? ORDER BY g.id LIMIT ? OFFSET ?",
        )
        .bind(user.id)
        .bind(page_size)
        .bind(offset)
        .fetch_all(&pool)
        .await?;
        (total, rows)
    };
    let data: Vec<Value> = rows
        .iter()
        .map(|r| json!({"name": r.get::<String, _>("name"), "id": r.get::<i64, _>("id")}))
        .collect();
    Ok(Json(json!({ "total": total, "data": data })))
}

#[allow(dead_code)]
pub async fn _unused(pool: &SqlitePool) {
    let _ = device_by_id(pool, "");
}

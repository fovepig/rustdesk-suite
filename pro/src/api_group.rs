//! "Accessible devices" panel: GET /api/users, /api/peers, /api/device-group/accessible
use crate::auth::{auth_user, has_scope};
use crate::model::{setting_bool, Device};
use crate::util::{page_bounds, ApiError, ApiResult};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

async fn read_accessible_gate(pool: &SqlitePool) -> ApiResult<()> {
    if setting_bool(pool, "disable_read_accessible", false).await {
        return Err(ApiError::bad("Retrieving accessible devices is disabled."));
    }
    Ok(())
}

pub async fn users(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    read_accessible_gate(&pool).await?;
    let (_c, page_size, offset) = page_bounds(&q);
    let status_filter: Option<i64> = q.get("status").and_then(|s| s.parse().ok());
    let see_all = has_scope(&pool, &user, "devices").await
        || setting_bool(&pool, "allow_non_admin_see_other_group", false).await;
    let (total, rows) = if see_all {
        match status_filter {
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
        }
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
    read_accessible_gate(&pool).await?;
    let (_c, page_size, offset) = page_bounds(&q);
    let see_all = has_scope(&pool, &user, "devices").await
        || setting_bool(&pool, "allow_non_admin_see_other_group", false).await;
    // Batch-load name maps once.
    let unames: HashMap<i64, (String, String, Option<i64>)> = sqlx::query(
        "SELECT id, name, display_name, strategy_id FROM users",
    )
    .fetch_all(&pool)
    .await?
    .iter()
    .map(|r| {
        (
            r.get::<i64, _>("id"),
            (
                r.get::<String, _>("name"),
                r.get::<String, _>("display_name"),
                r.get::<Option<i64>, _>("strategy_id"),
            ),
        )
    })
    .collect();
    let gnames: HashMap<i64, (String, Option<i64>)> = sqlx::query(
        "SELECT id, name, strategy_id FROM device_groups",
    )
    .fetch_all(&pool)
    .await?
    .iter()
    .map(|r| {
        (
            r.get::<i64, _>("id"),
            (r.get::<String, _>("name"), r.get::<Option<i64>, _>("strategy_id")),
        )
    })
    .collect();
    let snames: HashMap<i64, String> = sqlx::query("SELECT id, name FROM strategies")
        .fetch_all(&pool)
        .await?
        .iter()
        .map(|r| (r.get::<i64, _>("id"), r.get::<String, _>("name")))
        .collect();
    let rows = if see_all {
        sqlx::query("SELECT * FROM devices ORDER BY id").fetch_all(&pool).await?
    } else {
        sqlx::query("SELECT * FROM devices WHERE user_id = ? ORDER BY id")
            .bind(user.id)
            .fetch_all(&pool)
            .await?
    };
    let mut items: Vec<Value> = Vec::new();
    for r in rows {
        let d = match Device::from_row(&r) {
            Ok(d) => d,
            Err(_) => continue,
        };
        let (owner_name, owner_display, user_strategy) = match d.user_id.and_then(|uid| unames.get(&uid)) {
            Some((n, disp, sid)) => (
                n.clone(),
                if disp.is_empty() { n.clone() } else { disp.clone() },
                *sid,
            ),
            None => (String::new(), String::new(), None),
        };
        let (gname, group_strategy) = match d.device_group_id.and_then(|g| gnames.get(&g)) {
            Some((n, sid)) => (n.clone(), *sid),
            None => (String::new(), None),
        };
        let sname_of = |sid: Option<i64>| -> String {
            sid.and_then(|s| snames.get(&s)).cloned().unwrap_or_default()
        };
        let device_strategy = sname_of(d.strategy_id);
        let user_strategy_name = sname_of(user_strategy);
        let group_strategy_name = sname_of(group_strategy);
        let effective_id = d.strategy_id.or(user_strategy).or(group_strategy);
        // Official console renders "Device Strategy / User Strategy / Device Group Strategy"
        // ('-' = none at that level; a single '-' = the built-in Default strategy).
        let dash = |s: &str| if s.is_empty() { "-".to_string() } else { s.to_string() };
        let strategy_name = if device_strategy.is_empty() && user_strategy_name.is_empty() && group_strategy_name.is_empty() {
            "-".to_string()
        } else {
            format!("{} / {} / {}", dash(&device_strategy), dash(&user_strategy_name), dash(&group_strategy_name))
        };
        items.push(json!({
            "id": d.id,
            "guid": d.id,
            "info": d.peer_info(),
            "status": 1,
            "user": owner_display,
            "user_name": owner_name,
            "device_group_name": gname,
            "note": d.note,
            "device_name": d.hostname,
            "device_username": d.username,
            "os": d.os,
            "version": d.version,
            "ip": "",
            "last_online": d.last_seen_at,
            "is_online": d.is_online(),
            "created_at": d.created_at,
            "strategy": effective_id.map(|x| x.to_string()).unwrap_or_default(),
            "strategy_name": strategy_name,
            "user_strategy_name": user_strategy_name,
            "device_group_strategy_name": group_strategy_name,
            "disabled": false,
            "same_server": true,
        }));
    }
    // fuzzy filters used by the official console device list
    let fuzzy = |key: &str, items: &mut Vec<Value>| {
        if let Some(raw) = q.get(key) {
            let needle = raw.trim().trim_matches('%').to_ascii_lowercase();
            if !needle.is_empty() && needle != "-" {
                items.retain(|it| {
                    let field = match key {
                        "device_name" => it["device_name"].as_str().unwrap_or(""),
                        "device_username" => it["device_username"].as_str().unwrap_or(""),
                        "user_name" => it["user_name"].as_str().unwrap_or(""),
                        "group_name" | "device_group_name" => it["device_group_name"].as_str().unwrap_or(""),
                        "strategy_name" => it["strategy_name"].as_str().unwrap_or(""),
                        "user_strategy_name" => it["user_strategy_name"].as_str().unwrap_or(""),
                        "device_group_strategy_name" => it["device_group_strategy_name"].as_str().unwrap_or(""),
                        "ip" => it["ip"].as_str().unwrap_or(""),
                        "version" => it["version"].as_str().unwrap_or(""),
                        "os" => it["os"].as_str().unwrap_or(""),
                        "note" => it["note"].as_str().unwrap_or(""),
                        "id" => it["id"].as_str().unwrap_or(""),
                        _ => "",
                    };
                    field.to_ascii_lowercase().contains(&needle)
                });
            }
        }
    };
    for k in [
        "id", "device_name", "device_username", "user_name", "group_name", "device_group_name",
        "strategy_name", "user_strategy_name", "device_group_strategy_name", "ip", "version",
        "os", "note",
    ] {
        fuzzy(k, &mut items);
    }
    let total = items.len() as i64;
    let page: Vec<Value> = items
        .into_iter()
        .skip(offset.max(0) as usize)
        .take(page_size as usize)
        .collect();
    Ok(Json(json!({ "total": total, "data": page })))
}

pub async fn device_group_accessible(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    read_accessible_gate(&pool).await?;
    let (_c, page_size, offset) = page_bounds(&q);
    let see_all = has_scope(&pool, &user, "groups").await
        || setting_bool(&pool, "allow_non_admin_see_other_group", false).await;
    let (total, rows) = if see_all {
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

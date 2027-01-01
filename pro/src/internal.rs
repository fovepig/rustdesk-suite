//! Internal gateway consulted by the patched oss hbbs (`PRO_API_URL` env):
//!   POST /api/internal/hbbs/check   (header X-Pro-Secret)
//!   op=register_pk -> {"result": "ok" | "not_deployed" | "reject"}
//!   op=punch       -> {"result": "ok" | "deny", "reason": "..."}
//!
//! Gates implemented (settings, same names as official Pro's runtime flags):
//!   deployment_required            DEPLOYMENT_REQUIRED  (undeployed devices get NOT_DEPLOYED)
//!   disable_new_device             DISABLE_NEW_DEVICE   (unknown devices get NOT_DEPLOYED)
//!   id_change_support              ID_CHANGE_SUPPORT    (old_id -> new_id device transfer)
//!   access_require_login           ACCESS_REQUIRE_LOGIN (controller must be bound to an account)
//!   only_admin_access_unassigned   ONLY_ADMIN_ACCESS_UNASSIGNED
//!   control roles                  per-role device-group scoping for controllers
use crate::model::{device_by_id, setting_bool, user_by_id};
use crate::util::{now, parse_body, sv, ApiError, ApiResult};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};
use sqlx::SqlitePool;

async fn internal_secret(pool: &SqlitePool) -> String {
    if let Ok(s) = std::env::var("PRO_INTERNAL_SECRET") {
        if !s.is_empty() {
            return s;
        }
    }
    crate::model::setting(pool, "internal_secret").await.unwrap_or_default()
}

pub async fn hbbs_check(
    State(pool): State<SqlitePool>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    let expect = internal_secret(&pool).await;
    if !expect.is_empty() {
        let got = headers
            .get("x-pro-secret")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if !crate::util::ct_eq(got.as_bytes(), expect.as_bytes()) {
            return Err(ApiError::unauthorized("invalid internal secret"));
        }
    }
    let v = parse_body(&body);
    match sv(&v, "op").as_str() {
        "register_pk" => register_pk_check(&pool, &v).await,
        "punch" => punch_check(&pool, &v).await,
        "relay" => relay_check(&pool, &v).await,
        _ => Ok(Json(json!({"result": "ok"}))),
    }
}

async fn register_pk_check(pool: &SqlitePool, v: &Value) -> ApiResult<Json<Value>> {
    let id = sv(v, "id");
    let uuid = sv(v, "uuid");
    let old_id = sv(v, "old_id");
    if id.is_empty() {
        return Ok(Json(json!({"result": "ok"})));
    }
    // ID change: RegisterPk carries the previous id when the client renames its device ID.
    if !old_id.is_empty() && old_id != id {
        if !setting_bool(pool, "id_change_support", true).await {
            log::info!("pro gate: id change {} -> {} rejected (id_change_support disabled)", old_id, id);
            return Ok(Json(json!({"result": "reject"})));
        }
        if device_by_id(pool, &id).await?.is_none() && device_by_id(pool, &old_id).await?.is_some() {
            let t = now();
            sqlx::query("UPDATE devices SET id = ?, updated_at = ? WHERE id = ?")
                .bind(&id)
                .bind(t)
                .bind(&old_id)
                .execute(pool)
                .await?;
            let _ = sqlx::query("UPDATE ab_peers SET id = ?, updated_at = ? WHERE id = ?")
                .bind(&id)
                .bind(t)
                .bind(&old_id)
                .execute(pool)
                .await;
            log::info!("pro gate: device id changed {} -> {}", old_id, id);
        }
    }
    let deployment_required = setting_bool(pool, "deployment_required", false).await;
    match device_by_id(pool, &id).await? {
        Some(d) => {
            if deployment_required && !d.deployed {
                return Ok(Json(json!({"result": "not_deployed"})));
            }
            Ok(Json(json!({"result": "ok"})))
        }
        None => {
            if setting_bool(pool, "disable_new_device", false).await || deployment_required {
                return Ok(Json(json!({"result": "not_deployed"})));
            }
            // First sighting: make the device visible in the console right away.
            let t = now();
            sqlx::query(
                "INSERT OR IGNORE INTO devices (id, uuid, created_at, updated_at) VALUES (?, ?, ?, ?)",
            )
            .bind(&id)
            .bind(&uuid)
            .bind(t)
            .bind(t)
            .execute(pool)
            .await?;
            Ok(Json(json!({"result": "ok"})))
        }
    }
}

async fn punch_check(pool: &SqlitePool, v: &Value) -> ApiResult<Json<Value>> {
    let from_id = sv(v, "from_id");
    let to_id = sv(v, "to_id");
    let access_require_login = setting_bool(pool, "access_require_login", false).await;
    let only_admin_unassigned = setting_bool(pool, "only_admin_access_unassigned", false).await;
    if !access_require_login && !only_admin_unassigned {
        // Control roles may still apply; load requester identity either way.
    }
    let from_dev = if from_id.is_empty() { None } else { device_by_id(pool, &from_id).await? };
    let from_user = match from_dev.as_ref().and_then(|d| d.user_id) {
        Some(uid) => user_by_id(pool, uid).await?,
        None => None,
    };
    // Device-group grants through user groups (additive permission for the controller's account).
    let mut granted_gids: Vec<i64> = Vec::new();
    if let Some(u) = &from_user {
        granted_gids = sqlx::query_scalar(
            "SELECT g.device_group_id FROM user_group_members m JOIN user_group_device_groups g ON g.group_id = m.group_id WHERE m.user_id = ?",
        )
        .bind(u.id)
        .fetch_all(pool)
        .await?;
    }

    if access_require_login && from_user.is_none() {
        return Ok(Json(json!({"result": "deny", "reason": "Access requires login: the controlling device must be signed in to an account"})));
    }

    if let Some(target) = device_by_id(pool, &to_id).await? {
        if only_admin_unassigned && target.user_id.is_none() {
            if !from_user.as_ref().map(|u| u.is_admin).unwrap_or(false) {
                return Ok(Json(json!({"result": "deny", "reason": "Only administrators can access unassigned devices"})));
            }
        }
        // Control role: device-group scoping for the controller's account.
        if let Some(u) = &from_user {
            if let Some(rid) = u.control_role_id {
                let perms: Option<(String,)> =
                    sqlx::query_as("SELECT permissions FROM roles WHERE id = ? AND kind = 'control'")
                        .bind(rid)
                        .fetch_optional(pool)
                        .await?;
                if let Some((p,)) = perms {
                    let pv: Value = serde_json::from_str(&p).unwrap_or_default();
                    let all_groups = pv.get("all_groups").and_then(|x| x.as_bool()).unwrap_or(true);
                    let groups: Vec<i64> = pv
                        .get("groups")
                        .and_then(|x| x.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
                        .unwrap_or_default();
                    let own_device = target.user_id == Some(u.id);
                    let in_group = target.device_group_id.map(|g| groups.contains(&g)).unwrap_or(false);
                    let granted = target.device_group_id.map(|g| granted_gids.contains(&g)).unwrap_or(false);
                    if !all_groups && !own_device && !in_group && !granted {
                        return Ok(Json(json!({"result": "deny", "reason": "Device group is not permitted for your control role"})));
                    }
                }
            }
        }
    }
    Ok(Json(json!({"result": "ok"})))
}

/// IPv4 CIDR match used by the geo relay rules.
fn ip_in_cidr(ip: &str, cidr: &str) -> bool {
    let (base, bits) = match cidr.split_once('/') {
        Some(x) => x,
        None => (cidr, "32"),
    };
    let bits: u32 = bits.parse().unwrap_or(32);
    let (Ok(ip), Ok(base)) = (ip.parse::<std::net::Ipv4Addr>(), base.parse::<std::net::Ipv4Addr>()) else {
        return false;
    };
    if bits == 0 {
        return true;
    }
    if bits > 32 {
        return false;
    }
    let mask = u32::MAX << (32 - bits);
    (u32::from(ip) & mask) == (u32::from(base) & mask)
}

/// op=relay: pick a relay server for the client IP from the `relay_rules` setting
/// ([{cidr, relay}], first match wins). Empty relay = no override (hbbs default).
async fn relay_check(pool: &SqlitePool, v: &Value) -> ApiResult<Json<Value>> {
    let ip = sv(v, "ip");
    // 1) Explicit CIDR rules (relay_rules) always win.
    let rules = crate::model::json_setting(pool, "relay_rules").await;
    if let Some(arr) = rules.as_array() {
        for r in arr {
            let cidr = r.get("cidr").and_then(|x| x.as_str()).unwrap_or("");
            let relay = r.get("relay").and_then(|x| x.as_str()).unwrap_or("");
            if !cidr.is_empty() && !relay.is_empty() && ip_in_cidr(&ip, cidr) {
                return Ok(Json(json!({"relay": relay, "source": "cidr"})));
            }
        }
    }
    // 2) GeoIP country rules (geo_rules: {"CN": "relay:port", ..., "default": "relay:port"}).
    let geo = crate::model::json_setting(pool, "geo_rules").await;
    if let Some(map) = geo.as_object() {
        if !map.is_empty() {
            if let Ok(ipaddr) = ip.parse::<std::net::IpAddr>() {
                let cc = tokio::task::spawn_blocking(move || crate::geoip::lookup_country(&ipaddr))
                    .await
                    .ok()
                    .flatten();
                if let Some(cc) = cc {
                    if let Some(r) = map.get(&cc).and_then(|x| x.as_str()) {
                        if !r.is_empty() {
                            return Ok(Json(json!({"relay": r, "source": "geo", "country": cc})));
                        }
                    }
                }
            }
            if let Some(r) = map.get("default").and_then(|x| x.as_str()) {
                if !r.is_empty() {
                    return Ok(Json(json!({"relay": r, "source": "geo-default"})));
                }
            }
        }
    }
    Ok(Json(json!({"relay": ""})))
}

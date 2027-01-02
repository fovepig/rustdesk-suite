use crate::auth::{auth_user, create_token, verify_password};
use crate::model::{setting, user_by_name, user_by_id, User};
use crate::util::{now, parse_body, rand_token, sv, ApiError, ApiResult};
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::net::SocketAddr;

pub async fn bind_device(pool: &SqlitePool, user_id: i64, device_id: &str, uuid: &str) {
    if device_id.is_empty() || device_id.len() > 253 {
        return;
    }
    let t = now();
    let existing = sqlx::query_as::<_, (Option<i64>,)>("SELECT user_id FROM devices WHERE id = ?")
        .bind(device_id)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
    match existing {
        Some(_) => {
            let _ = sqlx::query("UPDATE devices SET user_id = ?, uuid = CASE WHEN ? <> '' THEN ? ELSE uuid END, updated_at = ? WHERE id = ?")
                .bind(user_id)
                .bind(uuid)
                .bind(uuid)
                .bind(t)
                .bind(device_id)
                .execute(pool)
                .await;
        }
        None => {
            let _ = sqlx::query(
                "INSERT INTO devices (id, uuid, user_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
            )
            .bind(device_id)
            .bind(uuid)
            .bind(user_id)
            .bind(t)
            .bind(t)
            .execute(pool)
            .await;
        }
    }
}

/// GET /api/login-options -> JSON array of strings
pub async fn login_options(State(pool): State<SqlitePool>) -> ApiResult<Json<Value>> {
    // Mirrors official Pro: a single `common-oidc/<json list>` entry (array of {name, icon}).
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM oidc_providers WHERE enabled = 1 ORDER BY id")
        .fetch_all(&pool)
        .await?;
    let providers: Vec<Value> = names.iter().map(|n| json!({"name": n})).collect();
    Ok(Json(json!([format!("common-oidc/{}", Value::Array(providers))])))
}

/// POST /api/login
pub async fn login(
    State(pool): State<SqlitePool>,
    ConnectInfo(caddr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Response> {
    let v = parse_body(&body);
    let typ = sv(&v, "type");
    // Real client IP for rate limiting: forwarding headers count only from trusted proxies
    // (settings `trusted_proxies` / `ip_header`; same model as hbbs IP_HEADER/TRUSTED_PROXY_CIDRS).
    let ip = crate::clientip::resolve(&pool, &headers, caddr.ip()).await.to_string();
    if typ == "email_code" || typ == "tfa_code" {
        return login_second_step(&pool, v, &ip).await;
    }
    let username = sv(&v, "username");
    let password = sv(&v, "password");
    if username.is_empty() {
        return Err(ApiError::bad("User not exist"));
    }
    // Brute-force protection: per (ip, username) and per ip failure windows.
    let ip_key = format!("login-ip:{ip}");
    let user_key = format!("login:{ip}:{}", username.to_lowercase());
    let too_many = "Too many failed attempts, please try again later";
    if !crate::util::rate_allowed(&user_key, 10, 600) || !crate::util::rate_allowed(&ip_key, 50, 600) {
        return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, too_many));
    }
    let mut user = match user_by_name(&pool, &username).await? {
        Some(u) => {
            if !verify_password(&password, &u.password_hash).await {
                crate::util::rate_fail(&user_key, 600);
                crate::util::rate_fail(&ip_key, 600);
                return Err(ApiError::bad("Wrong password"));
            }
            u
        }
        None => {
            // Fallback to LDAP if configured.
            match crate::ldap::authenticate(&pool, &username, &password).await {
                Ok(Some(u)) => u,
                Ok(None) => {
                    crate::util::rate_fail(&user_key, 600);
                    crate::util::rate_fail(&ip_key, 600);
                    return Err(ApiError::bad("User not exist"));
                }
                Err(e) => {
                    log::warn!("ldap auth error: {e:#}");
                    crate::util::rate_fail(&user_key, 600);
                    crate::util::rate_fail(&ip_key, 600);
                    return Err(ApiError::bad("User not exist"));
                }
            }
        }
    };
    crate::util::rate_clear(&user_key);
    // The built-in default account (admin / test1234): the first web login forces a
    // password change (covers databases created before the flag existed).
    if user.name.eq_ignore_ascii_case("admin") && password == "test1234" && !user.must_change_password {
        user.must_change_password = true;
        let _ = sqlx::query("UPDATE users SET must_change_password = 1 WHERE id = ?")
            .bind(user.id)
            .execute(&pool)
            .await;
    }
    if user.status == 0 {
        return Err(ApiError::bad("Account is disabled"));
    }
    if user.status < 0 {
        return Err(ApiError::bad("Account is not verified"));
    }
    if !user.tfa_enabled
        && user.third_auth_type.is_empty()
        && crate::model::setting_bool(&pool, "new_user_enforce_tfa", false).await
    {
        return Err(ApiError::bad("2FA is required: ask the administrator to enable 2FA for this account"));
    }
    if user.tfa_enabled && !user.tfa_secret.is_empty() {
        // Ask for TOTP.
        let secret = rand_token(24);
        sqlx::query("INSERT OR REPLACE INTO tfa_pending (secret, user_id, created_at) VALUES (?, ?, ?)")
            .bind(&secret)
            .bind(user.id)
            .bind(now())
            .execute(&pool)
            .await?;
        return Ok(Json(json!({
            "access_token": Value::Null,
            "type": "email_check",
            "tfa_type": "tfa_check",
            "secret": secret,
            "user": {
                "name": user.name,
                "display_name": user.display_name,
                "email": user.email,
                "status": user.status,
                "info": {},
            }
        }))
        .into_response());
    }
    if crate::model::setting_bool(&pool, "email_tfa_enabled", false).await
        && !user.email.is_empty()
        && user.third_auth_type.is_empty()
    {
        // E-mail verification code (email_check flow): send a 6-digit code, wait for step 2.
        let secret = rand_token(16);
        let code = format!("{:06}", rand::random::<u32>() % 1_000_000);
        sqlx::query("INSERT OR REPLACE INTO email_codes (secret, user_id, code, created_at) VALUES (?, ?, ?, ?)")
            .bind(&secret)
            .bind(user.id)
            .bind(&code)
            .bind(now())
            .execute(&pool)
            .await?;
        let site = setting(&pool, "site_name").await.unwrap_or_default();
        let subject = format!("[{}] 登录验证码", if site.is_empty() { "RustDesk" } else { &site });
        let text = format!("你好 {},\n\n你的登录验证码是：{}\n10 分钟内有效。\n", user.name, code);
        if let Err(e) = crate::smtp::send(&pool, &user.email, &subject, &text).await {
            log::warn!("email tfa send failed: {e}");
            return Err(ApiError::bad("Failed to send verification email"));
        }
        return Ok(Json(json!({
            "access_token": Value::Null,
            "type": "email_check",
            "tfa_type": "",
            "secret": secret,
            "user": {
                "name": user.name,
                "display_name": user.display_name,
                "email": user.email,
                "status": user.status,
                "info": {},
            }
        }))
        .into_response());
    }
    finish_login(&pool, &mut user, &v).await
}

async fn login_second_step(pool: &SqlitePool, v: Value, ip: &str) -> ApiResult<Response> {
    let secret = sv(&v, "secret");
    let username = sv(&v, "username");
    let code = {
        let c = sv(&v, "tfaCode");
        if c.is_empty() { sv(&v, "verificationCode") } else { c }
    };
    // Resolve the pending login first so brute-force counters are keyed by USER + client IP.
    // (A fresh `secret` is issued on every step-1 login; per-secret counters could be reset
    // simply by logging in again with the account password.)
    let email_pending = sqlx::query_as::<_, (i64, String, i64)>(
        "SELECT user_id, code, created_at FROM email_codes WHERE secret = ?",
    )
    .bind(&secret)
    .fetch_optional(pool)
    .await?;
    let tfa_pending = if email_pending.is_none() {
        sqlx::query_as::<_, (i64, i64)>("SELECT user_id, created_at FROM tfa_pending WHERE secret = ?")
            .bind(&secret)
            .fetch_optional(pool)
            .await?
    } else {
        None
    };
    let pending_uid: i64 = match (&email_pending, &tfa_pending) {
        (Some((uid, _, _)), _) => *uid,
        (_, Some((uid, _))) => *uid,
        _ => return Err(ApiError::bad("Verification expired, please retry")),
    };
    let too_many = "Too many failed attempts, please try again later";
    let code_user_key = format!("code-user:{pending_uid}");
    let ip_key = format!("login-ip:{ip}");
    if !crate::util::rate_allowed(&code_user_key, 10, 600)
        || !crate::util::rate_allowed(&ip_key, 50, 600)
    {
        return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, too_many));
    }
    // E-mail verification code flow (password verified on step 1, code mailed to the user).
    if let Some((user_id, expected, created_at)) = email_pending {
        if now() - created_at > 600 {
            return Err(ApiError::bad("Verification expired, please retry"));
        }
        let mut user = user_by_id(pool, user_id)
            .await?
            .ok_or_else(|| ApiError::bad("User not exist"))?;
        if code.trim() != expected {
            crate::util::rate_fail(&code_user_key, 600);
            crate::util::rate_fail(&ip_key, 600);
            return Err(ApiError::bad("Wrong code"));
        }
        crate::util::rate_clear(&code_user_key);
        sqlx::query("DELETE FROM email_codes WHERE secret = ?").bind(&secret).execute(pool).await?;
        if user.status == 0 {
            return Err(ApiError::bad("Account is disabled"));
        }
        return finish_login(pool, &mut user, &v).await;
    }
    let (user_id, created_at) =
        tfa_pending.ok_or_else(|| ApiError::bad("Verification expired, please retry"))?;
    if now() - created_at > 600 {
        return Err(ApiError::bad("Verification expired, please retry"));
    }
    let mut user = user_by_id(pool, user_id)
        .await?
        .ok_or_else(|| ApiError::bad("User not exist"))?;
    if !username.is_empty() && !username.eq_ignore_ascii_case(&user.name) {
        return Err(ApiError::bad("User not exist"));
    }
    let Some(sec) = crate::totp::from_base32(&user.tfa_secret) else {
        return Err(ApiError::bad("2FA is not configured"));
    };
    let code_ok = crate::totp::verify(&sec, &code) || crate::auth::verify_backup_code(pool, user.id, &code).await;
    if !code_ok {
        crate::util::rate_fail(&code_user_key, 600);
        crate::util::rate_fail(&ip_key, 600);
        return Err(ApiError::bad("Wrong code"));
    }
    crate::util::rate_clear(&code_user_key);
    sqlx::query("DELETE FROM tfa_pending WHERE secret = ?")
        .bind(&secret)
        .execute(pool)
        .await?;
    if user.status == 0 {
        return Err(ApiError::bad("Account is disabled"));
    }
    finish_login(pool, &mut user, &v).await
}

pub async fn finish_login(pool: &SqlitePool, user: &mut User, v: &Value) -> ApiResult<Response> {
    let device_id = sv(v, "id");
    let uuid = sv(v, "uuid");
    bind_device(pool, user.id, &device_id, &uuid).await;
    let t = now();
    sqlx::query("UPDATE users SET last_login_at = ? WHERE id = ?")
        .bind(t)
        .bind(user.id)
        .execute(pool)
        .await?;
    // Record a login event in the audit stream (best effort).
    let _ = sqlx::query(
        "INSERT INTO audits (guid, ts, kind, device_id, action, data, user_id) VALUES (?, ?, 'login', ?, 'login', ?, ?)",
    )
    .bind(crate::util::new_guid())
    .bind(t)
    .bind(&device_id)
    .bind(json!({"user": user.name, "device_info": v.get("deviceInfo").cloned().unwrap_or(Value::Null), "ip": ""}).to_string())
    .bind(user.id)
    .execute(pool)
    .await;
    let token = create_token(pool, user.id, &device_id, &uuid).await?;
    Ok(Json(json!({
        "access_token": token,
        "type": "access_token",
        "tfa_type": "",
        "secret": "",
        "user": user.payload(),
    }))
    .into_response())
}

/// POST /api/currentUser
pub async fn current_user(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = auth_user(&pool, &headers).await?;
    Ok(Json(user.payload()))
}

/// POST /api/logout
pub async fn logout(State(pool): State<SqlitePool>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    if let Some(tok) = crate::auth::bearer(&headers) {
        let hash = crate::util::sha256_hex(tok.as_bytes());
        let _ = sqlx::query("DELETE FROM auth_tokens WHERE token_hash = ?")
            .bind(&hash)
            .execute(&pool)
            .await;
    }
    Ok(Json(json!({})))
}

// ---------------------------------------------------------------------------
// OIDC endpoints
// ---------------------------------------------------------------------------

/// POST /api/oidc/auth  {op, id, uuid, deviceInfo, apiDomain}
pub async fn oidc_auth(State(pool): State<SqlitePool>, body: String) -> ApiResult<Json<Value>> {
    let v = parse_body(&body);
    crate::oidc::start(&pool, &v).await.map(Json)
}

/// GET /api/oidc/auth-query?code=&id=&uuid=
pub async fn oidc_auth_query(
    State(pool): State<SqlitePool>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let code = q.get("code").cloned().unwrap_or_default();
    crate::oidc::query(&pool, &code).await.map(Json)
}

/// GET /api/oidc/callback?state=&code=
pub async fn oidc_callback(
    State(pool): State<SqlitePool>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    match crate::oidc::callback(&pool, &q).await {
        Ok(()) => Html(
            "<html><body style=\"font-family:sans-serif;text-align:center;padding-top:60px\">\
             <h2>Login complete</h2><p>You can close this window and return to RustDesk.</p></body></html>",
        )
        .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Html(format!(
                "<html><body style=\"font-family:sans-serif;text-align:center;padding-top:60px\">\
                 <h2>Login failed</h2><p>{}</p></body></html>",
                e.msg.replace('<', "&lt;")
            )),
        )
            .into_response(),
    }
}

/// GET /api/version and /api/test / /api/health
pub async fn version() -> Json<Value> {
    Json(json!({"version": env!("CARGO_PKG_VERSION"), "product": "rustdesk-pro (rustdesk-suite)"}))
}

pub async fn health(State(pool): State<SqlitePool>) -> Json<Value> {
    let devices: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM devices").fetch_one(&pool).await.unwrap_or(0);
    Json(json!({"ok": true, "devices": devices, "site_name": setting(&pool, "site_name").await.unwrap_or_default()}))
}

// ---------------------------------------------------------------------------
// Invites (public pages): GET /api/invite/check?token=... , POST /api/invite/accept
// ---------------------------------------------------------------------------

async fn valid_invite(pool: &SqlitePool, token: &str) -> Option<(String, String)> {
    if token.len() < 16 {
        return None;
    }
    let hash = crate::util::sha256_hex(token.as_bytes());
    let row = sqlx::query_as::<_, (i64, i64, String)>("SELECT user_id, expires_at, email FROM invites WHERE token_hash = ? AND used = 0")
        .bind(&hash)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()?;
    let (user_id, expires_at, email) = row;
    if expires_at < now() {
        return None;
    }
    let user = user_by_id(pool, user_id).await.ok().flatten()?;
    Some((user.name, email))
}

/// GET /api/invite/check?token=...
pub async fn invite_check(
    State(pool): State<SqlitePool>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let token = q.get("token").cloned().unwrap_or_default();
    match valid_invite(&pool, &token).await {
        Some((name, email)) => Ok(Json(json!({"name": name, "email": email}))),
        None => Err(ApiError::not_found("Invite is invalid or expired")),
    }
}

/// POST /api/invite/accept {token, password}
pub async fn invite_accept(State(pool): State<SqlitePool>, body: String) -> ApiResult<Json<Value>> {
    let v = parse_body(&body);
    let token = sv(&v, "token");
    let password = sv(&v, "password");
    if password.len() < 6 {
        return Err(ApiError::bad("Password must be at least 6 characters"));
    }
    let Some((name, _email)) = valid_invite(&pool, &token).await else {
        return Err(ApiError::not_found("Invite is invalid or expired"));
    };
    let user = user_by_name(&pool, &name).await?.ok_or_else(|| ApiError::not_found("User not exist"))?;
    let hash = crate::auth::hash_password(&password).await?;
    sqlx::query("UPDATE users SET password_hash = ?, must_change_password = 0, status = CASE WHEN status = -1 THEN 1 ELSE status END, updated_at = ? WHERE id = ?")
        .bind(&hash)
        .bind(now())
        .bind(user.id)
        .execute(&pool)
        .await?;
    let th = crate::util::sha256_hex(token.as_bytes());
    sqlx::query("UPDATE invites SET used = 1 WHERE token_hash = ?").bind(&th).execute(&pool).await?;
    Ok(Json(json!({"ok": true})))
}

/// POST /api/password/reset-request {email} — e-mails a one-time set-password link.
/// Always returns ok (no account enumeration).
pub async fn password_reset_request(State(pool): State<SqlitePool>, body: String) -> ApiResult<Json<Value>> {
    let v = parse_body(&body);
    let email = sv(&v, "email").trim().to_string();
    if !email.is_empty() {
        if let Some(user) = user_by_name(&pool, &email).await? {
            if !user.email.is_empty() && user.email.eq_ignore_ascii_case(&email) {
                let token = crate::util::rand_token(24);
                let hash = crate::util::sha256_hex(token.as_bytes());
                let t = now();
                let _ = sqlx::query(
                    "INSERT INTO invites (token_hash, user_id, email, expires_at, used, created_at) VALUES (?, ?, ?, ?, 0, ?)",
                )
                .bind(&hash)
                .bind(user.id)
                .bind(&user.email)
                .bind(t + 3600)
                .bind(t)
                .execute(&pool)
                .await;
                let base = setting(&pool, "api_base_url").await.unwrap_or_default().trim_end_matches('/').to_string();
                let url = format!("{base}/invite?token={token}");
                let site = setting(&pool, "site_name").await.unwrap_or_default();
                let subject = format!("[{}] 重置密码", if site.is_empty() { "RustDesk" } else { &site });
                let text = format!("你好 {},\n\n点击下面的链接设置新密码（1 小时内有效）：\n{}\n", user.name, url);
                let _ = crate::smtp::send(&pool, &user.email, &subject, &text).await;
            }
        }
    }
    Ok(Json(json!({"ok": true})))
}

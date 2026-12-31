use crate::model::{user_by_id, User};
use crate::util::{now, sha256_hex, ApiError, ApiResult};
use axum::http::HeaderMap;
use sqlx::SqlitePool;

pub fn bearer(headers: &HeaderMap) -> Option<String> {
    let h = headers.get("authorization")?.to_str().ok()?;
    let h = h.trim();
    if h.len() > 7 && h[..7].eq_ignore_ascii_case("bearer ") {
        let t = h[7..].trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        }
    } else if !h.is_empty() {
        Some(h.to_string())
    } else {
        None
    }
}

/// Issue an opaque access token for a user (login session). Stored hashed; sliding 7-day expiry.
pub async fn create_token(
    pool: &SqlitePool,
    user_id: i64,
    device_id: &str,
    device_uuid: &str,
) -> ApiResult<String> {
    let token = crate::util::rand_token(32);
    let hash = sha256_hex(token.as_bytes());
    let t = now();
    sqlx::query(
        "INSERT INTO auth_tokens (token_hash, user_id, device_id, device_uuid, created_at, expires_at, last_used_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&hash)
    .bind(user_id)
    .bind(device_id)
    .bind(device_uuid)
    .bind(t)
    .bind(t + 7 * 86400)
    .bind(t)
    .execute(pool)
    .await?;
    Ok(token)
}

pub enum Principal {
    User(User),
    ApiToken(String),
}

/// Resolve `Authorization: Bearer <token>` to a logged-in user (or fail 401).
pub async fn auth_user(pool: &SqlitePool, headers: &HeaderMap) -> ApiResult<User> {
    let tok = bearer(headers).ok_or_else(|| ApiError::unauthorized("Login required"))?;
    let hash = sha256_hex(tok.as_bytes());
    let row = sqlx::query_as::<_, (i64, i64, i64)>(
        "SELECT user_id, expires_at, last_used_at FROM auth_tokens WHERE token_hash = ?",
    )
    .bind(&hash)
    .fetch_optional(pool)
    .await?;
    let Some((user_id, expires_at, _)) = row else {
        return Err(ApiError::unauthorized("Login required"));
    };
    let t = now();
    if expires_at < t {
        sqlx::query("DELETE FROM auth_tokens WHERE token_hash = ?")
            .bind(&hash)
            .execute(pool)
            .await?;
        return Err(ApiError::unauthorized("Login expired"));
    }
    let user = user_by_id(pool, user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("User not exist"))?;
    if user.status == 0 {
        return Err(ApiError::unauthorized("Account is disabled"));
    }
    // Sliding expiration, refreshed at most once a minute to avoid write amplification.
    if let Some(exp) = sqlx::query_as::<_, (i64,)>("SELECT last_used_at FROM auth_tokens WHERE token_hash = ?")
        .bind(&hash)
        .fetch_optional(pool)
        .await?
    {
        if t - exp.0 > 60 {
            sqlx::query("UPDATE auth_tokens SET last_used_at = ?, expires_at = ? WHERE token_hash = ?")
                .bind(t)
                .bind(t + 7 * 86400)
                .bind(&hash)
                .execute(pool)
                .await?;
        }
    }
    Ok(user)
}

pub async fn require_admin(pool: &SqlitePool, headers: &HeaderMap) -> ApiResult<User> {
    let u = auth_user(pool, headers).await?;
    if !u.is_admin {
        return Err(ApiError::forbidden("Admin required!"));
    }
    Ok(u)
}

/// Accept either an admin login token or a server API token (used by /api/devices/*).
pub async fn check_api_or_admin(pool: &SqlitePool, headers: &HeaderMap) -> ApiResult<()> {
    let tok = bearer(headers).ok_or_else(|| ApiError::unauthorized("Login required"))?;
    let hash = sha256_hex(tok.as_bytes());
    // 1) server API token
    if let Some((id,)) = sqlx::query_as::<_, (i64,)>("SELECT id FROM api_tokens WHERE token_hash = ?")
        .bind(&hash)
        .fetch_optional(pool)
        .await?
    {
        let _ = sqlx::query("UPDATE api_tokens SET last_used_at = ? WHERE id = ?")
            .bind(now())
            .bind(id)
            .execute(pool)
            .await;
        return Ok(());
    }
    // 2) admin account token
    match auth_user(pool, headers).await {
        Ok(u) if u.is_admin => Ok(()),
        _ => Err(ApiError::unauthorized("Invalid API token")),
    }
}

pub async fn verify_password(password: &str, hash: &str) -> bool {
    if hash.is_empty() {
        return false;
    }
    let password = password.to_string();
    let hash = hash.to_string();
    tokio::task::spawn_blocking(move || bcrypt::verify(password, &hash).unwrap_or(false))
        .await
        .unwrap_or(false)
}

pub async fn hash_password(password: &str) -> ApiResult<String> {
    let pw = password.to_string();
    tokio::task::spawn_blocking(move || bcrypt::hash(pw, 10))
        .await
        .map_err(|e| ApiError::internal(format!("hash task: {e}")))?
        .map_err(|e| ApiError::internal(format!("hash error: {e}")))
}

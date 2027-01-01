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

/// Hours a login session stays valid; 0 (default) = sliding 7-day session.
async fn session_expire_hours(pool: &SqlitePool) -> i64 {
    crate::model::setting(pool, "session_expire_hours")
        .await
        .unwrap_or_default()
        .trim()
        .parse()
        .unwrap_or(0)
        .clamp(0, 24 * 365)
}

/// Issue an opaque access token for a user (login session). Stored hashed; sliding 7-day expiry,
/// or a fixed lifetime when `session_expire_hours` is configured (SESSION_EXPIRE_SINCE_LOGIN).
pub async fn create_token(
    pool: &SqlitePool,
    user_id: i64,
    device_id: &str,
    device_uuid: &str,
) -> ApiResult<String> {
    let token = crate::util::rand_token(32);
    let hash = sha256_hex(token.as_bytes());
    let t = now();
    let hours = session_expire_hours(pool).await;
    let expires = if hours > 0 { t + hours * 3600 } else { t + 7 * 86400 };
    sqlx::query(
        "INSERT INTO auth_tokens (token_hash, user_id, device_id, device_uuid, created_at, expires_at, last_used_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&hash)
    .bind(user_id)
    .bind(device_id)
    .bind(device_uuid)
    .bind(t)
    .bind(expires)
    .bind(t)
    .execute(pool)
    .await?;
    Ok(token)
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
    // With a fixed `session_expire_hours` configured the expiry never slides.
    let fixed_session = session_expire_hours(pool).await > 0;
    if let Some(exp) = sqlx::query_as::<_, (i64,)>("SELECT last_used_at FROM auth_tokens WHERE token_hash = ?")
        .bind(&hash)
        .fetch_optional(pool)
        .await?
    {
        if t - exp.0 > 60 {
            if fixed_session {
                sqlx::query("UPDATE auth_tokens SET last_used_at = ? WHERE token_hash = ?")
                    .bind(t)
                    .bind(&hash)
                    .execute(pool)
                    .await?;
            } else {
                sqlx::query("UPDATE auth_tokens SET last_used_at = ?, expires_at = ? WHERE token_hash = ?")
                    .bind(t)
                    .bind(t + 7 * 86400)
                    .bind(&hash)
                    .execute(pool)
                    .await?;
            }
        }
    }
    Ok(user)
}

type RoleCache = std::sync::Mutex<std::collections::HashMap<i64, (std::time::Instant, Vec<String>)>>;

fn role_cache() -> &'static RoleCache {
    static C: std::sync::OnceLock<RoleCache> = std::sync::OnceLock::new();
    C.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

const ROLE_SCOPES_TTL: std::time::Duration = std::time::Duration::from_secs(5);

/// Drop cached scopes after a role is edited/deleted (called from the role admin handlers).
pub fn invalidate_role_scopes(role_id: i64) {
    if let Ok(mut c) = role_cache().lock() {
        c.remove(&role_id);
    }
}

/// Scopes granted to a console operator. `["*"]` for primary admins.
pub async fn console_scopes(pool: &SqlitePool, user: &User) -> Vec<String> {
    if user.is_admin {
        return vec!["*".to_string()];
    }
    let Some(rid) = user.admin_role_id else { return Vec::new() };
    if let Ok(c) = role_cache().lock() {
        if let Some((ts, scopes)) = c.get(&rid) {
            if ts.elapsed() < ROLE_SCOPES_TTL {
                return scopes.clone();
            }
        }
    }
    let row = sqlx::query_as::<_, (String,)>("SELECT permissions FROM roles WHERE id = ? AND kind = 'admin'")
        .bind(rid)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
    let scopes: Vec<String> = match row {
        Some((p,)) => {
            let v: serde_json::Value = serde_json::from_str(&p).unwrap_or_default();
            v.get("scopes")
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default()
        }
        None => Vec::new(),
    };
    if let Ok(mut c) = role_cache().lock() {
        c.insert(rid, (std::time::Instant::now(), scopes.clone()));
    }
    scopes
}

pub async fn has_scope(pool: &SqlitePool, user: &User, scope: &str) -> bool {
    if user.is_admin {
        return true;
    }
    let scopes = console_scopes(pool, user).await;
    scopes.iter().any(|s| s == "*" || s == scope)
}

/// Requires a logged-in console operator holding `scope` (empty scope = any operator).
pub async fn require_scope(pool: &SqlitePool, headers: &HeaderMap, scope: &str) -> ApiResult<User> {
    let u = auth_user(pool, headers).await?;
    if u.is_admin {
        return Ok(u);
    }
    let scopes = console_scopes(pool, &u).await;
    if scopes.is_empty() {
        return Err(ApiError::forbidden("Admin required!"));
    }
    if scope.is_empty() || scopes.iter().any(|s| s == "*" || s == scope) {
        return Ok(u);
    }
    Err(ApiError::forbidden(format!("Permission denied: missing scope '{scope}'")))
}

/// Verify a TOTP backup code for the user (one-time use). Returns true on success.
pub async fn verify_backup_code(pool: &SqlitePool, user_id: i64, code: &str) -> bool {
    let code = code.trim().to_ascii_lowercase();
    if code.len() < 6 {
        return false;
    }
    let hash = sha256_hex(code.as_bytes());
    let row = sqlx::query_as::<_, (i64,)>("SELECT used FROM tfa_backup_codes WHERE user_id = ? AND code_hash = ?")
        .bind(user_id)
        .bind(&hash)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
    match row {
        Some((0,)) => {
            let _ = sqlx::query("UPDATE tfa_backup_codes SET used = 1 WHERE user_id = ? AND code_hash = ?")
                .bind(user_id)
                .bind(&hash)
                .execute(pool)
                .await;
            true
        }
        _ => false,
    }
}

/// Generate fresh backup codes for a user (replaces existing ones). Returns the plain codes.
pub async fn generate_backup_codes(pool: &SqlitePool, user_id: i64, n: usize) -> ApiResult<Vec<String>> {
    sqlx::query("DELETE FROM tfa_backup_codes WHERE user_id = ?").bind(user_id).execute(pool).await?;
    let mut out = Vec::new();
    for _ in 0..n {
        let code = crate::util::rand_token(4); // 8 hex chars
        let hash = sha256_hex(code.as_bytes());
        sqlx::query("INSERT OR IGNORE INTO tfa_backup_codes (user_id, code_hash, used, created_at) VALUES (?, ?, 0, ?)")
            .bind(user_id)
            .bind(&hash)
            .bind(now())
            .execute(pool)
            .await?;
        out.push(code);
    }
    Ok(out)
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

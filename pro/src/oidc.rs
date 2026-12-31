//! OIDC login (authorization code flow) compatible with the RustDesk client polling contract:
//!   POST /api/oidc/auth        -> {"code": "...", "url": "https://..."}
//!   GET  /api/oidc/callback    (provider redirects here)
//!   GET  /api/oidc/auth-query  -> {"error":"No authed oidc is found"} until done, then AuthBody
use crate::model::{setting, user_by_name, User};
use crate::util::{new_guid, now, parse_body, query_opt, rand_token, sv, ApiError, ApiResult};
use axum::extract::State;
use axum::Json;
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

fn discovery_cache() -> &'static Mutex<HashMap<String, Value>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

async fn fetch_discovery(issuer: &str) -> anyhow::Result<Value> {
    if let Ok(cache) = discovery_cache().lock() {
        if let Some(v) = cache.get(issuer) {
            return Ok(v.clone());
        }
    }
    let url = format!("{}/.well-known/openid-configuration", issuer.trim_end_matches('/'));
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build()?;
    let v: Value = client.get(&url).send().await?.error_for_status()?.json().await?;
    if let Ok(mut cache) = discovery_cache().lock() {
        cache.insert(issuer.to_string(), v.clone());
    }
    Ok(v)
}

#[derive(Clone)]
struct Provider {
    name: String,
    issuer: String,
    client_id: String,
    client_secret: String,
    scopes: String,
}

async fn provider(pool: &SqlitePool, name: &str) -> ApiResult<Provider> {
    let row = sqlx::query("SELECT name, issuer, client_id, client_secret, scopes FROM oidc_providers WHERE name = ? AND enabled = 1")
        .bind(name)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| ApiError::not_found("Unknown OIDC provider"))?;
    Ok(Provider {
        name: row.get("name"),
        issuer: row.get("issuer"),
        client_id: row.get("client_id"),
        client_secret: row.get("client_secret"),
        scopes: row.get("scopes"),
    })
}

fn api_base(pool: &SqlitePool, body: &Value) -> String {
    // Prefer the client-supplied apiDomain; fall back to settings.
    let d = sv(body, "apiDomain");
    if !d.is_empty() {
        return d.trim_end_matches('/').to_string();
    }
    String::new()
}

/// POST /api/oidc/auth
pub async fn start(pool: &SqlitePool, v: &Value) -> ApiResult<Value> {
    let op = sv(v, "op");
    if op.is_empty() {
        return Err(ApiError::bad("missing op"));
    }
    let p = provider(pool, &op).await?;
    let disc = fetch_discovery(&p.issuer)
        .await
        .map_err(|e| ApiError::bad(format!("OIDC discovery failed: {e}")))?;
    let auth_endpoint = disc["authorization_endpoint"]
        .as_str()
        .ok_or_else(|| ApiError::bad("OIDC discovery: no authorization_endpoint"))?;
    let mut base = api_base(pool, v);
    if base.is_empty() {
        base = setting(pool, "api_base_url").await.unwrap_or_default().trim_end_matches('/').to_string();
    }
    if base.is_empty() {
        return Err(ApiError::bad("api server address unknown"));
    }
    let redirect_uri = format!("{base}/api/oidc/callback");
    let code = rand_token(16);
    let state = rand_token(16);
    sqlx::query(
        "INSERT INTO oidc_pending (code, state, op, device_id, device_uuid, result, created_at) VALUES (?, ?, ?, ?, ?, '', ?)",
    )
    .bind(&code)
    .bind(&state)
    .bind(&op)
    .bind(sv(v, "id"))
    .bind(sv(v, "uuid"))
    .bind(now())
    .execute(pool)
    .await?;
    // cleanup stale pending rows
    let _ = sqlx::query("DELETE FROM oidc_pending WHERE created_at < ?").bind(now() - 3600).execute(pool).await;
    let sep = if auth_endpoint.contains('?') { '&' } else { '?' };
    let url = format!(
        "{auth_endpoint}{sep}response_type=code&client_id={}&redirect_uri={}&scope={}&state={}",
        urlencoding::encode(&p.client_id),
        urlencoding::encode(&redirect_uri),
        urlencoding::encode(if p.scopes.is_empty() { "openid profile email" } else { &p.scopes }),
        urlencoding::encode(&state),
    );
    Ok(json!({ "code": code, "url": url }))
}

/// GET /api/oidc/auth-query?code=...
pub async fn query(pool: &SqlitePool, code: &str) -> ApiResult<Value> {
    if code.is_empty() {
        return Ok(json!({"error": "No authed oidc is found"}));
    }
    let row = sqlx::query("SELECT result FROM oidc_pending WHERE code = ?")
        .bind(code)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => {
            let result: String = r.get("result");
            if result.is_empty() {
                Ok(json!({"error": "No authed oidc is found"}))
            } else {
                let v: Value = serde_json::from_str(&result).unwrap_or_else(|_| json!({}));
                Ok(v)
            }
        }
        None => Ok(json!({"error": "No authed oidc is found"})),
    }
}

/// GET /api/oidc/callback?state=&code=
pub async fn callback(pool: &SqlitePool, q: &HashMap<String, String>) -> ApiResult<()> {
    if let Some(err) = query_opt(q, "error") {
        return Err(ApiError::bad(format!("OIDC error: {err}")));
    }
    let state = q.get("state").cloned().unwrap_or_default();
    let code = q.get("code").cloned().unwrap_or_default();
    let pending = sqlx::query(
        "SELECT code, op, device_id, device_uuid FROM oidc_pending WHERE state = ? AND result = '' ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&state)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| ApiError::bad("unknown or expired login state"))?;
    let pending_code: String = pending.get("code");
    let op: String = pending.get("op");
    let device_id: String = pending.get("device_id");
    let device_uuid: String = pending.get("device_uuid");
    let p = provider(pool, &op).await?;
    let disc = fetch_discovery(&p.issuer)
        .await
        .map_err(|e| ApiError::bad(format!("OIDC discovery failed: {e}")))?;
    let token_endpoint = disc["token_endpoint"]
        .as_str()
        .ok_or_else(|| ApiError::bad("OIDC discovery: no token_endpoint"))?;
    let redirect_uri = format!("{}/api/oidc/callback", {
        let b = setting(pool, "api_base_url").await.unwrap_or_default();
        b.trim_end_matches('/').to_string()
    });
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build()?;
    let params = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", redirect_uri.as_str()),
        ("client_id", p.client_id.as_str()),
        ("client_secret", p.client_secret.as_str()),
    ];
    let resp: Value = client.post(token_endpoint).form(&params).send().await?.json().await?;
    let id_token = resp["id_token"].as_str().unwrap_or_default().to_string();
    if id_token.is_empty() {
        return Err(ApiError::bad("OIDC token response missing id_token"));
    }
    let claims = verify_or_decode_id_token(&client, &disc, &id_token, &p.client_id).await;
    let sub = claims["sub"].as_str().unwrap_or_default().to_string();
    let email = claims["email"].as_str().unwrap_or_default().to_string();
    let name = claims["preferred_username"]
        .as_str()
        .or_else(|| claims["name"].as_str())
        .unwrap_or_default()
        .to_string();
    if sub.is_empty() {
        return Err(ApiError::bad("OIDC id_token missing sub"));
    }
    let mut user = find_or_create_oidc_user(pool, &op, &sub, &email, &name).await?;
    if user.status == 0 {
        return Err(ApiError::bad("Account is disabled"));
    }
    crate::api_auth::bind_device(pool, user.id, &device_id, &device_uuid).await;
    let t = now();
    let _ = sqlx::query("UPDATE users SET last_login_at = ? WHERE id = ?").bind(t).bind(user.id).execute(pool).await;
    let token = crate::auth::create_token(pool, user.id, &device_id, &device_uuid).await?;
    let body = json!({
        "access_token": token,
        "type": "access_token",
        "tfa_type": "",
        "secret": "",
        "user": user.payload(),
    });
    sqlx::query("UPDATE oidc_pending SET result = ? WHERE code = ?")
        .bind(body.to_string())
        .bind(&pending_code)
        .execute(pool)
        .await?;
    user.updated_at = t;
    Ok(())
}

async fn find_or_create_oidc_user(
    pool: &SqlitePool,
    op: &str,
    sub: &str,
    email: &str,
    name: &str,
) -> ApiResult<User> {
    let sub_key = format!("{op}:{sub}");
    let row = sqlx::query("SELECT * FROM users WHERE oidc_sub = ? LIMIT 1")
        .bind(&sub_key)
        .fetch_optional(pool)
        .await?;
    if let Some(r) = row {
        return Ok(User::from_row(&r)?);
    }
    if !email.is_empty() {
        if let Some(u) = user_by_name(pool, email).await? {
            sqlx::query("UPDATE users SET oidc_sub = ?, third_auth_type = CASE WHEN third_auth_type = '' THEN ? ELSE third_auth_type END WHERE id = ?")
                .bind(&sub_key)
                .bind(op)
                .bind(u.id)
                .execute(pool)
                .await?;
            return Ok(u);
        }
    }
    let base = if !name.is_empty() {
        name.to_string()
    } else if !email.is_empty() {
        email.split('@').next().unwrap_or(email).to_string()
    } else {
        format!("oidc-{}", &crate::util::sha256_hex(sub.as_bytes())[..8])
    };
    let mut username = base.clone();
    for i in 0..50 {
        if user_by_name(pool, &username).await?.is_none() {
            break;
        }
        username = format!("{base}{i}");
    }
    let t = now();
    sqlx::query(
        "INSERT INTO users (name, display_name, email, password_hash, status, is_admin, third_auth_type, oidc_sub, created_at, updated_at) \
         VALUES (?, ?, ?, '', 1, 0, ?, ?, ?, ?)",
    )
    .bind(&username)
    .bind(&username)
    .bind(email)
    .bind(op)
    .bind(&sub_key)
    .bind(t)
    .bind(t)
    .execute(pool)
    .await?;
    user_by_name(pool, &username)
        .await?
        .ok_or_else(|| ApiError::internal("failed to create oidc user"))
}

/// Verify id_token signature via JWKS when available; fall back to payload decode (with warning).
async fn verify_or_decode_id_token(
    client: &reqwest::Client,
    disc: &Value,
    token: &str,
    client_id: &str,
) -> Value {
    let header = jsonwebtoken::decode_header(token).ok();
    let payload = decode_jwt_payload(token);
    let Some(jwks_uri) = disc["jwks_uri"].as_str() else {
        log::warn!("OIDC: no jwks_uri in discovery; id_token signature not verified");
        return payload.unwrap_or_else(|| json!({}));
    };
    let Some(header) = header else {
        return payload.unwrap_or_else(|| json!({}));
    };
    match async {
        let jwks: jsonwebtoken::jwk::JwkSet = client.get(jwks_uri).send().await?.json().await?;
        let jwk = jwks
            .keys
            .iter()
            .find(|k| match (&header.kid, &k.common.key_id) {
                (Some(kid), Some(jkid)) => kid == jkid,
                _ => true,
            })
            .ok_or_else(|| anyhow::anyhow!("no matching jwk"))?
            .clone();
        let key = jsonwebtoken::DecodingKey::from_jwk(&jwk)?;
        let mut val = jsonwebtoken::Validation::new(header.alg);
        val.set_audience(&[client_id]);
        val.validate_aud = true;
        let data = jsonwebtoken::decode::<Value>(token, &key, &val)?;
        Ok::<Value, anyhow::Error>(data.claims)
    }
    .await
    {
        Ok(claims) => claims,
        Err(e) => {
            log::warn!("OIDC id_token verification failed ({e:#}); using unverified payload");
            payload.unwrap_or_else(|| json!({}))
        }
    }
}

fn decode_jwt_payload(token: &str) -> Option<Value> {
    let part = token.split('.').nth(1)?;
    use base64::Engine;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(part).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[allow(dead_code)]
pub fn _unused(_: Json<Value>, _: State<SqlitePool>) {
    let _ = (parse_body(""), new_guid());
}

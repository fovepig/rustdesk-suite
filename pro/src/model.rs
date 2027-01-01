use serde_json::{json, Value};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub display_name: String,
    pub email: String,
    pub password_hash: String,
    pub avatar: String,
    pub note: String,
    pub status: i64,
    pub is_admin: bool,
    pub tfa_secret: String,
    pub tfa_enabled: bool,
    pub third_auth_type: String,
    pub strategy_id: Option<i64>,
    pub admin_role_id: Option<i64>,
    pub control_role_id: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_login_at: i64,
}

impl User {
    pub fn from_row(r: &SqliteRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: r.try_get("id")?,
            name: r.try_get("name")?,
            display_name: r.try_get("display_name")?,
            email: r.try_get("email")?,
            password_hash: r.try_get("password_hash")?,
            avatar: r.try_get("avatar")?,
            note: r.try_get("note")?,
            status: r.try_get("status")?,
            is_admin: r.try_get::<i64, _>("is_admin")? != 0,
            tfa_secret: r.try_get("tfa_secret")?,
            tfa_enabled: r.try_get::<i64, _>("tfa_enabled")? != 0,
            third_auth_type: r.try_get("third_auth_type")?,
            strategy_id: r.try_get("strategy_id")?,
            admin_role_id: r.try_get("admin_role_id").unwrap_or(None),
            control_role_id: r.try_get("control_role_id").unwrap_or(None),
            created_at: r.try_get("created_at")?,
            updated_at: r.try_get("updated_at")?,
            last_login_at: r.try_get("last_login_at")?,
        })
    }

    /// Wire payload expected by the client (`UserPayload`).
    pub fn payload(&self) -> Value {
        let mut v = json!({
            "name": self.name,
            "display_name": self.display_name,
            "avatar": self.avatar,
            "email": self.email,
            "note": self.note,
            "status": self.status,
            "info": {},
            "is_admin": self.is_admin,
            "third_auth_type": if self.third_auth_type.is_empty() { Value::Null } else { Value::String(self.third_auth_type.clone()) },
            "verifier": Value::Null,
        });
        if let Some(s) = &self.strategy_id {
            v["strategy_id"] = json!(s);
        }
        v["id"] = json!(self.id);
        v["created_at"] = json!(self.created_at);
        v["last_login_at"] = json!(self.last_login_at);
        v
    }
}

pub async fn user_by_id(pool: &SqlitePool, id: i64) -> Result<Option<User>, sqlx::Error> {
    let row = sqlx::query("SELECT * FROM users WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => Ok(Some(User::from_row(&r)?)),
        None => Ok(None),
    }
}

pub async fn user_by_name(pool: &SqlitePool, name: &str) -> Result<Option<User>, sqlx::Error> {
    let row = sqlx::query("SELECT * FROM users WHERE name = ? COLLATE NOCASE OR (email <> '' AND email = ? COLLATE NOCASE) LIMIT 1")
        .bind(name)
        .bind(name)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => Ok(Some(User::from_row(&r)?)),
        None => Ok(None),
    }
}

#[derive(Debug, Clone, Default)]
pub struct Device {
    pub id: String,
    pub uuid: String,
    pub pk: String,
    pub user_id: Option<i64>,
    pub device_group_id: Option<i64>,
    pub strategy_id: Option<i64>,
    pub note: String,
    pub username: String,
    pub hostname: String,
    pub os: String,
    pub version: String,
    pub cpu: String,
    pub memory: String,
    pub info: String,
    pub deployed: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub last_seen_at: i64,
    pub online_conns: String,
    pub disconnect_conns: String,
    pub force_sysinfo: bool,
}

impl Device {
    pub fn from_row(r: &SqliteRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: r.try_get("id")?,
            uuid: r.try_get("uuid")?,
            pk: r.try_get("pk")?,
            user_id: r.try_get("user_id")?,
            device_group_id: r.try_get("device_group_id")?,
            strategy_id: r.try_get("strategy_id")?,
            note: r.try_get("note")?,
            username: r.try_get("username")?,
            hostname: r.try_get("hostname")?,
            os: r.try_get("os")?,
            version: r.try_get("version")?,
            cpu: r.try_get("cpu")?,
            memory: r.try_get("memory")?,
            info: r.try_get("info")?,
            deployed: r.try_get::<i64, _>("deployed")? != 0,
            created_at: r.try_get("created_at")?,
            updated_at: r.try_get("updated_at")?,
            last_seen_at: r.try_get("last_seen_at")?,
            online_conns: r.try_get("online_conns")?,
            disconnect_conns: r.try_get("disconnect_conns")?,
            force_sysinfo: r.try_get::<i64, _>("force_sysinfo")? != 0,
        })
    }

    pub fn is_online(&self) -> bool {
        let now = crate::util::now();
        // Heartbeats arrive every 3s (active) / 15s (idle); allow generous slack.
        now - self.last_seen_at <= 60
    }

    /// `info` object for `PeerPayload` (the group/accessible panel).
    pub fn peer_info(&self) -> Value {
        let mut info = serde_json::from_str::<Value>(&self.info).unwrap_or_else(|_| json!({}));
        if !info.is_object() {
            info = json!({});
        }
        if !self.username.is_empty() {
            info["username"] = json!(self.username);
        }
        info["device_name"] = json!(self.hostname);
        if !self.os.is_empty() && info.get("os").is_none() {
            info["os"] = json!(self.os);
        }
        info
    }
}

pub async fn device_by_id(pool: &SqlitePool, id: &str) -> Result<Option<Device>, sqlx::Error> {
    let row = sqlx::query("SELECT * FROM devices WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => Ok(Some(Device::from_row(&r)?)),
        None => Ok(None),
    }
}

pub async fn group_name(pool: &SqlitePool, id: Option<i64>) -> Result<String, sqlx::Error> {
    let Some(id) = id else { return Ok(String::new()) };
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM device_groups WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(name.unwrap_or_default())
}

pub async fn user_name_by_id(pool: &SqlitePool, id: Option<i64>) -> Result<String, sqlx::Error> {
    let Some(id) = id else { return Ok(String::new()) };
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM users WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(name.unwrap_or_default())
}

type SettingsCache = std::sync::RwLock<std::collections::HashMap<String, (std::time::Instant, String)>>;

fn settings_cache() -> &'static SettingsCache {
    static C: std::sync::OnceLock<SettingsCache> = std::sync::OnceLock::new();
    C.get_or_init(|| std::sync::RwLock::new(std::collections::HashMap::new()))
}

/// Short TTL so hot paths (auth, heartbeat, relay checks) avoid a SQLite round-trip per request.
/// Same-process writes go through `set_setting`, which updates the cache write-through.
const SETTINGS_TTL: std::time::Duration = std::time::Duration::from_secs(3);

/// Read a setting value (plain string) from `settings` table.
pub async fn setting(pool: &SqlitePool, key: &str) -> Result<String, sqlx::Error> {
    if let Ok(c) = settings_cache().read() {
        if let Some((ts, v)) = c.get(key) {
            if ts.elapsed() < SETTINGS_TTL {
                return Ok(v.clone());
            }
        }
    }
    let v: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    let out = v.unwrap_or_default();
    if let Ok(mut c) = settings_cache().write() {
        c.insert(key.to_string(), (std::time::Instant::now(), out.clone()));
    }
    Ok(out)
}

pub async fn set_setting(pool: &SqlitePool, key: &str, value: &str) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .bind(key)
        .bind(value)
        .execute(pool)
        .await?;
    if let Ok(mut c) = settings_cache().write() {
        c.insert(key.to_string(), (std::time::Instant::now(), value.to_string()));
    }
    Ok(())
}

pub async fn setting_bool(pool: &SqlitePool, key: &str, default: bool) -> bool {
    let s = setting(pool, key).await.unwrap_or_default();
    let s = s.trim().to_ascii_lowercase();
    if s.is_empty() {
        return default;
    }
    matches!(s.as_str(), "1" | "true" | "y" | "yes" | "on")
}

pub async fn json_setting(pool: &SqlitePool, key: &str) -> Value {
    let s = setting(pool, key).await.unwrap_or_default();
    if s.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&s).unwrap_or(Value::Null)
    }
}

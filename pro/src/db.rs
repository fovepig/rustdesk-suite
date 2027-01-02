use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS users (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  display_name TEXT NOT NULL DEFAULT '',
  email TEXT NOT NULL DEFAULT '',
  password_hash TEXT NOT NULL DEFAULT '',
  avatar TEXT NOT NULL DEFAULT '',
  note TEXT NOT NULL DEFAULT '',
  status INTEGER NOT NULL DEFAULT 1,
  is_admin INTEGER NOT NULL DEFAULT 0,
  must_change_password INTEGER NOT NULL DEFAULT 0,
  tfa_secret TEXT NOT NULL DEFAULT '',
  tfa_enabled INTEGER NOT NULL DEFAULT 0,
  tfa_pending_secret TEXT NOT NULL DEFAULT '',
  third_auth_type TEXT NOT NULL DEFAULT '',
  oidc_sub TEXT NOT NULL DEFAULT '',
  strategy_id INTEGER,
  created_at INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL DEFAULT 0,
  last_login_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS auth_tokens (
  token_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL,
  device_id TEXT NOT NULL DEFAULT '',
  device_uuid TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL DEFAULT 0,
  expires_at INTEGER NOT NULL DEFAULT 0,
  last_used_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS devices (
  id TEXT PRIMARY KEY,
  uuid TEXT NOT NULL DEFAULT '',
  pk TEXT NOT NULL DEFAULT '',
  user_id INTEGER,
  device_group_id INTEGER,
  strategy_id INTEGER,
  note TEXT NOT NULL DEFAULT '',
  username TEXT NOT NULL DEFAULT '',
  hostname TEXT NOT NULL DEFAULT '',
  os TEXT NOT NULL DEFAULT '',
  version TEXT NOT NULL DEFAULT '',
  cpu TEXT NOT NULL DEFAULT '',
  memory TEXT NOT NULL DEFAULT '',
  info TEXT NOT NULL DEFAULT '{}',
  deployed INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL DEFAULT 0,
  last_seen_at INTEGER NOT NULL DEFAULT 0,
  online_conns TEXT NOT NULL DEFAULT '[]',
  disconnect_conns TEXT NOT NULL DEFAULT '[]',
  force_sysinfo INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS device_groups (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  note TEXT NOT NULL DEFAULT '',
  strategy_id INTEGER,
  created_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS strategies (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  config_options TEXT NOT NULL DEFAULT '{}',
  extra TEXT NOT NULL DEFAULT '{}',
  enabled INTEGER NOT NULL DEFAULT 1,
  updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS ab_personal (
  user_id INTEGER PRIMARY KEY,
  guid TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS ab_profiles (
  guid TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  owner_id INTEGER NOT NULL DEFAULT 0,
  note TEXT NOT NULL DEFAULT '',
  info TEXT NOT NULL DEFAULT '{}',
  rule INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS ab_grants (
  guid TEXT NOT NULL,
  user_id INTEGER NOT NULL,
  rule INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY (guid, user_id)
);
CREATE TABLE IF NOT EXISTS ab_peers (
  ab_guid TEXT NOT NULL,
  id TEXT NOT NULL,
  hash TEXT NOT NULL DEFAULT '',
  password TEXT NOT NULL DEFAULT '',
  alias TEXT NOT NULL DEFAULT '',
  note TEXT NOT NULL DEFAULT '',
  username TEXT NOT NULL DEFAULT '',
  hostname TEXT NOT NULL DEFAULT '',
  platform TEXT NOT NULL DEFAULT '',
  tags TEXT NOT NULL DEFAULT '[]',
  force_always_relay TEXT NOT NULL DEFAULT 'false',
  rdp_port TEXT NOT NULL DEFAULT '',
  rdp_username TEXT NOT NULL DEFAULT '',
  login_name TEXT NOT NULL DEFAULT '',
  device_group_name TEXT NOT NULL DEFAULT '',
  same_server INTEGER,
  updated_at INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (ab_guid, id)
);
CREATE TABLE IF NOT EXISTS ab_tags (
  ab_guid TEXT NOT NULL,
  name TEXT NOT NULL,
  color INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (ab_guid, name)
);
CREATE TABLE IF NOT EXISTS audits (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  guid TEXT NOT NULL DEFAULT '',
  ts INTEGER NOT NULL DEFAULT 0,
  kind TEXT NOT NULL DEFAULT 'conn',
  device_id TEXT NOT NULL DEFAULT '',
  peer_id TEXT NOT NULL DEFAULT '',
  peer_name TEXT NOT NULL DEFAULT '',
  conn_id INTEGER NOT NULL DEFAULT 0,
  session_id TEXT NOT NULL DEFAULT '',
  action TEXT NOT NULL DEFAULT '',
  typ INTEGER NOT NULL DEFAULT 0,
  ip TEXT NOT NULL DEFAULT '',
  note TEXT NOT NULL DEFAULT '',
  data TEXT NOT NULL DEFAULT '{}',
  nonce TEXT NOT NULL DEFAULT '',
  ended INTEGER NOT NULL DEFAULT 0,
  user_id INTEGER
);
CREATE TABLE IF NOT EXISTS audit_nonces (
  nonce TEXT PRIMARY KEY,
  ts INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS api_tokens (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  token_hash TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL DEFAULT 0,
  last_used_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS oidc_pending (
  code TEXT PRIMARY KEY,
  state TEXT NOT NULL DEFAULT '',
  op TEXT NOT NULL DEFAULT '',
  device_id TEXT NOT NULL DEFAULT '',
  device_uuid TEXT NOT NULL DEFAULT '',
  result TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS oidc_providers (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  issuer TEXT NOT NULL,
  client_id TEXT NOT NULL DEFAULT '',
  client_secret TEXT NOT NULL DEFAULT '',
  scopes TEXT NOT NULL DEFAULT 'openid profile email',
  enabled INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS tfa_pending (
  secret TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL,
  created_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS switch_grants (
  verifier TEXT PRIMARY KEY,
  device_id TEXT NOT NULL DEFAULT '',
  ts INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS roles (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL DEFAULT 'admin',
  permissions TEXT NOT NULL DEFAULT '{}',
  note TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS tfa_backup_codes (
  user_id INTEGER NOT NULL,
  code_hash TEXT NOT NULL,
  used INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (user_id, code_hash)
);
CREATE TABLE IF NOT EXISTS invites (
  token_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL,
  email TEXT NOT NULL DEFAULT '',
  expires_at INTEGER NOT NULL DEFAULT 0,
  used INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS user_groups (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  note TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS user_group_members (
  group_id INTEGER NOT NULL,
  user_id INTEGER NOT NULL,
  PRIMARY KEY (group_id, user_id)
);
CREATE TABLE IF NOT EXISTS user_group_device_groups (
  group_id INTEGER NOT NULL,
  device_group_id INTEGER NOT NULL,
  PRIMARY KEY (group_id, device_group_id)
);
CREATE TABLE IF NOT EXISTS email_codes (
  secret TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL,
  code TEXT NOT NULL,
  created_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS ab_bin (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ab_guid TEXT NOT NULL,
  peer_id TEXT NOT NULL,
  data TEXT NOT NULL,
  deleted_by INTEGER,
  deleted_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS custom_clients (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  server TEXT NOT NULL DEFAULT '',
  api_server TEXT NOT NULL DEFAULT '',
  key TEXT NOT NULL DEFAULT '',
  presets TEXT NOT NULL DEFAULT '{}',
  version INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS records (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  size INTEGER NOT NULL DEFAULT 0,
  head BLOB,
  created_at INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL DEFAULT 0
);
"#;

pub async fn init(path: &str) -> anyhow::Result<SqlitePool> {
    let opts = SqliteConnectOptions::from_str(&format!("sqlite://{path}"))
        .unwrap_or_else(|_| SqliteConnectOptions::new().filename(path))
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal);
    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(opts)
        .await?;
    sqlx::raw_sql(SCHEMA).execute(&pool).await?;
    // Lightweight migrations for databases created by earlier versions (tracked via user_version).
    let schema_version: i64 = sqlx::query_scalar("PRAGMA user_version").fetch_one(&pool).await.unwrap_or(0);
    if schema_version < 1 {
        for stmt in [
            "ALTER TABLE users ADD COLUMN admin_role_id INTEGER",
            "ALTER TABLE users ADD COLUMN control_role_id INTEGER",
            "ALTER TABLE devices ADD COLUMN strategy_id INTEGER",
        ] {
            let _ = sqlx::raw_sql(stmt).execute(&pool).await;
        }
    }
    if schema_version < 2 {
        let _ = sqlx::raw_sql("ALTER TABLE strategies ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1")
            .execute(&pool)
            .await;
    }
    if schema_version < 2 {
        let _ = sqlx::raw_sql("PRAGMA user_version = 2").execute(&pool).await;
    }
    if schema_version < 3 {
        let _ = sqlx::raw_sql("ALTER TABLE users ADD COLUMN must_change_password INTEGER NOT NULL DEFAULT 0")
            .execute(&pool)
            .await;
        let _ = sqlx::raw_sql("PRAGMA user_version = 3").execute(&pool).await;
    }
    // Seed default admin account on first run: admin / test1234.
    // must_change_password=1 -> the first web login forces a password change.
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(&pool)
        .await?;
    if count == 0 {
        let hash = bcrypt::hash("test1234", 10)?;
        let now = crate::util::now();
        sqlx::query(
            "INSERT INTO users (name, display_name, password_hash, status, is_admin, must_change_password, created_at, updated_at) \
             VALUES ('admin', 'admin', ?, 1, 1, 1, ?, ?)",
        )
        .bind(&hash)
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await?;
        log::info!("created default admin account: admin / test1234 (a password change is required on first login)");
    }
    Ok(pool)
}

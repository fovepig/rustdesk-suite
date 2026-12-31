//! LDAP login: when enabled in settings (`ldap` JSON), users that do not exist locally are
//! authenticated against the directory (search+bind), then auto-provisioned as local users.
use crate::model::User;
use crate::util::{now, ApiResult};
use serde_json::Value;
use sqlx::SqlitePool;

#[derive(Debug, Clone, Default)]
pub struct LdapConfig {
    pub enabled: bool,
    pub url: String,           // ldap://host:389
    pub base_dn: String,       // dc=example,dc=com
    pub bind_dn: String,       // cn=admin,dc=example,dc=com (service account, optional)
    pub bind_password: String,
    pub user_filter: String,   // (&(objectClass=person)(uid={}))
    pub attr_name: String,     // uid / sAMAccountName / mail
    pub attr_email: String,    // mail
    pub attr_display: String,  // cn / displayName
}

pub async fn config(pool: &SqlitePool) -> LdapConfig {
    let v = crate::model::json_setting(pool, "ldap").await;
    let mut c = LdapConfig {
        url: String::new(),
        base_dn: String::new(),
        bind_dn: String::new(),
        bind_password: String::new(),
        user_filter: "(&(objectClass=person)(uid={}))".to_string(),
        attr_name: "uid".into(),
        attr_email: "mail".into(),
        attr_display: "cn".into(),
        enabled: false,
    };
    if let Value::Object(m) = v {
        let g = |k: &str| m.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        c.enabled = m.get("enabled").and_then(|x| x.as_bool()).unwrap_or(false);
        let s = g("url");
        if !s.is_empty() {
            c.url = s;
        }
        let s = g("base_dn");
        if !s.is_empty() {
            c.base_dn = s;
        }
        let s = g("bind_dn");
        if !s.is_empty() {
            c.bind_dn = s;
        }
        let s = g("bind_password");
        if !s.is_empty() && s != "********" {
            c.bind_password = s;
        }
        let s = g("user_filter");
        if !s.is_empty() {
            c.user_filter = s;
        }
        let s = g("attr_name");
        if !s.is_empty() {
            c.attr_name = s;
        }
        let s = g("attr_email");
        if !s.is_empty() {
            c.attr_email = s;
        }
        let s = g("attr_display");
        if !s.is_empty() {
            c.attr_display = s;
        }
    }
    c
}

/// Try LDAP auth. Returns Some(user) if bind succeeds (auto-creating local account).
pub async fn authenticate(pool: &SqlitePool, username: &str, password: &str) -> anyhow::Result<Option<User>> {
    let cfg = config(pool).await;
    if !cfg.enabled || cfg.url.is_empty() || password.is_empty() {
        return Ok(None);
    }
    // Prevent LDAP filter injection in the login name.
    if username.contains('(') || username.contains(')') || username.contains('*') || username.contains('\0') {
        return Ok(None);
    }
    use ldap3::{LdapConnAsync, Scope, SearchEntry};

    let (conn, mut ldap) = LdapConnAsync::new(&cfg.url).await?;
    tokio::spawn(async move {
        let _ = conn.drive().await;
    });
    // Bind as service account (or anonymous) to search the user's DN.
    if !cfg.bind_dn.is_empty() {
        ldap.simple_bind(&cfg.bind_dn, &cfg.bind_password).await?.success()?;
    }
    let filter = cfg.user_filter.replace("{}", username);
    let attrs: Vec<String> = vec!["dn".to_string(), cfg.attr_email.clone(), cfg.attr_display.clone()];
    let (entries, _res) = ldap
        .search(&cfg.base_dn, Scope::Subtree, &filter, attrs)
        .await?
        .success()?;
    let Some(entry) = entries.into_iter().next() else {
        let _ = ldap.unbind().await;
        return Ok(None);
    };
    let se = SearchEntry::construct(entry);
    let user_dn = se.dn.clone();
    let email = se.attrs.get(&cfg.attr_email).and_then(|v| v.first()).cloned().unwrap_or_default();
    let display = se.attrs.get(&cfg.attr_display).and_then(|v| v.first()).cloned().unwrap_or_default();

    // Re-bind as the user to verify the password.
    let (conn2, mut ldap2) = LdapConnAsync::new(&cfg.url).await?;
    tokio::spawn(async move {
        let _ = conn2.drive().await;
    });
    match ldap2.simple_bind(&user_dn, password).await {
        Ok(res) if res.rc == 0 => {
            let _ = ldap2.unbind().await;
        }
        _ => {
            let _ = ldap2.unbind().await;
            return Ok(None);
        }
    }
    let _ = ldap.unbind().await;

    // Auto-provision local user on first login.
    if let Some(u) = crate::model::user_by_name(pool, username).await? {
        return Ok(Some(u));
    }
    let t = now();
    sqlx::query(
        "INSERT INTO users (name, display_name, email, password_hash, status, is_admin, created_at, updated_at) \
         VALUES (?, ?, ?, '', 1, 0, ?, ?)",
    )
    .bind(username)
    .bind(if display.is_empty() { username.to_string() } else { display })
    .bind(email)
    .bind(t)
    .bind(t)
    .execute(pool)
    .await?;
    Ok(crate::model::user_by_name(pool, username).await?)
}

#[allow(dead_code)]
pub fn sanitize(v: &Value) -> Value {
    // Return config for admin UI with the bind password masked.
    let mut v = v.clone();
    if v.get("bind_password").and_then(|x| x.as_str()).map(|s| !s.is_empty()).unwrap_or(false) {
        v["bind_password"] = Value::String("********".into());
    }
    v
}

#[allow(dead_code)]
pub fn check(_: ApiResult<()>) {}

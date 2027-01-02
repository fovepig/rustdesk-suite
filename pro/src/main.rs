mod admin;
mod api_ab;
mod api_audit;
mod api_auth;
mod api_deploy;
mod api_group;
mod api_sync;
mod auth;
mod clientip;
mod compat;
mod db;
mod geoip;
mod internal;
mod ldap;
mod model;
mod oidc;
mod smtp;
mod totp;
mod util;

use axum::extract::DefaultBodyLimit;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde_json::json;
use sqlx::SqlitePool;
use std::net::SocketAddr;
use std::path::PathBuf;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_JS: &str = include_str!("../web/app.js");
const STYLE_CSS: &str = include_str!("../web/style.css");
const PWCHANGE_JS: &str = include_str!("../web/pwchange.js");

async fn index() -> Response {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], INDEX_HTML).into_response()
}
async fn app_js() -> Response {
    ([(header::CONTENT_TYPE, "application/javascript; charset=utf-8")], APP_JS).into_response()
}
async fn style_css() -> Response {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], STYLE_CSS).into_response()
}
async fn pwchange_js() -> Response {
    ([(header::CONTENT_TYPE, "application/javascript; charset=utf-8")], PWCHANGE_JS).into_response()
}
async fn api_not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))).into_response()
}
/// `/`: the official WebUI when its bundle is installed in data/webui (redirect to
/// /static/index.html), otherwise the built-in console.
async fn root() -> Response {
    if compat::webui_present() {
        (StatusCode::SEE_OTHER, [(header::LOCATION, "/static/index.html")]).into_response()
    } else {
        index().await
    }
}
async fn favicon() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

fn app(pool: SqlitePool) -> Router {
    let router = Router::new()
        // ---- static web console / official WebUI hosting ----
        .route("/", get(root))
        .route("/console", get(index))
        .route("/invite", get(index))
        .route("/static/{*path}", get(compat::static_asset))
        .route("/favicon.ico", get(favicon))
        .route("/avatar/{name}", get(compat::avatar_get))
        .route("/assets/app.js", get(app_js))
        .route("/assets/style.css", get(style_css))
        .route("/assets/pwchange.js", get(pwchange_js))
        // ---- internal gateway for the patched hbbs (X-Pro-Secret) ----
        .route("/api/internal/hbbs/check", post(internal::hbbs_check))
        // ---- public invite pages ----
        .route("/api/invite/check", get(api_auth::invite_check))
        .route("/api/invite/accept", post(api_auth::invite_accept))
        .route("/api/password/reset-request", post(api_auth::password_reset_request))
        // ---- client contract: auth / account ----
        .route("/api/login-options", get(api_auth::login_options))
        .route("/api/login", post(api_auth::login))
        .route("/api/currentUser", post(api_auth::current_user))
        .route("/api/logout", post(api_auth::logout))
        .route("/api/oidc/auth", post(api_auth::oidc_auth))
        .route("/api/oidc/auth-query", get(api_auth::oidc_auth_query))
        .route("/api/oidc/callback", get(api_auth::oidc_callback))
        // ---- device deployment ----
        .route("/api/devices/deploy", post(api_deploy::deploy))
        .route("/api/devices/cli", post(api_deploy::cli))
        // ---- address book (multi) ----
        .route("/api/ab/personal", get(api_ab::ab_personal).post(api_ab::ab_personal))
        .route("/api/ab/settings", post(api_ab::ab_settings))
        .route("/api/ab/shared/profiles", get(api_ab::ab_shared_profiles).post(api_ab::ab_shared_profiles))
        .route("/api/ab/shared-profiles", post(api_ab::ab_shared_profiles))
        .route("/api/ab/shared_profiles", post(api_ab::ab_shared_profiles))
        .route("/api/ab/peers", get(api_ab::ab_peers).post(api_ab::ab_peers))
        .route("/api/ab/tags/{guid}", get(api_ab::ab_tags).post(api_ab::ab_tags))
        .route("/api/ab/peer/add/{guid}", post(api_ab::ab_peer_add))
        .route("/api/ab/peer/update/{guid}", put(api_ab::ab_peer_update))
        .route("/api/ab/peer/{guid}", delete(api_ab::ab_peer_delete))
        .route("/api/ab/tag/add/{guid}", post(api_ab::ab_tag_add))
        .route("/api/ab/tag/rename/{guid}", put(api_ab::ab_tag_rename))
        .route("/api/ab/tag/update/{guid}", put(api_ab::ab_tag_update))
        .route("/api/ab/tag/{guid}", delete(api_ab::ab_tag_delete))
        // ---- address book (legacy single) ----
        .route("/api/ab/get", post(api_ab::legacy_ab_get_post))
        .route("/api/ab", get(api_ab::legacy_ab_get).post(api_ab::legacy_ab_post))
        // ---- accessible devices panel ----
        .route("/api/users", get(api_group::users))
        .route("/api/peers", get(api_group::peers))
        .route("/api/device-group/accessible", get(api_group::device_group_accessible))
        // ---- host process: sysinfo / heartbeat / switch-grant / record ----
        .route("/api/sysinfo", post(api_sync::sysinfo))
        .route("/api/sysinfo_ver", post(api_sync::sysinfo_ver))
        .route("/api/heartbeat", post(api_sync::heartbeat))
        .route("/api/switch-grant", post(api_sync::switch_grant))
        .route("/api/record", post(api_sync::record_upload))
        // ---- audits ----
        .route("/api/audit/conn", post(api_audit::audit_conn).get(api_audit::audit_list_conn))
        .route("/api/audit/file", post(api_audit::audit_file).get(api_audit::audit_list_file))
        .route("/api/audit/alarm", post(api_audit::audit_alarm).get(api_audit::audit_list_alarm))
        .route("/api/audit/conn/active", get(api_audit::audit_conn_active))
        .route("/api/audit/{typ}", get(api_audit::audit_list))
        .route("/api/audit", put(api_audit::audit_update_note))
        // ---- official WebUI compatibility layer (RustDesk Server Pro console API) ----
        .route("/api/initialState", post(compat::initial_state))
        .route("/api/cfg", get(compat::cfg))
        .route("/api/user/info", get(compat::user_info))
        .route("/api/used_count", get(compat::used_count))
        .route("/api/names", get(compat::names))
        .route("/api/session/exp_time", get(compat::session_exp_get).put(compat::session_exp_put))
        .route("/api/id-change-support", get(compat::id_change_get).put(compat::id_change_put))
        .route("/api/check/read", get(compat::check_read))
        .route("/api/notices", get(compat::notices))
        .route("/api/account/password-state", get(compat::account_password_state))
        .route("/api/account/change-credentials", post(compat::account_change_credentials))
        .route("/api/audits/conn", get(compat::audits_conn))
        .route("/api/audits/file", get(compat::audits_file))
        .route("/api/audits/alarm", get(compat::audits_alarm))
        .route("/api/audits/console", get(compat::audits_console))
        .route("/api/audit/disconnect", post(compat::audit_disconnect))
        .route("/api/user-list", get(compat::user_list))
        .route("/api/user", post(compat::user_create).put(compat::user_update))
        .route("/api/user/{id}", delete(compat::user_delete))
        .route("/api/enable-users", put(compat::enable_users))
        .route("/api/user/note", put(compat::users_note))
        .route("/api/user/sessions", get(compat::user_sessions))
        .route("/api/user/delete-session", put(compat::user_delete_session))
        .route("/api/user/force-logout", post(compat::user_force_logout))
        .route("/api/user/avatar", post(compat::user_avatar_upload).delete(compat::user_avatar_delete))
        .route("/api/user/disable_login_verification", put(compat::disable_login_verification))
        .route("/api/user/verification-code", post(compat::user_verification_code))
        .route("/api/user/update-verify", post(compat::user_update_verify))
        .route("/api/verify/user", post(compat::verify_user))
        .route("/api/verify/update", post(compat::verify_update))
        .route("/api/user/unsubscribe-email", put(compat::user_unsubscribe_email))
        .route("/api/user/reset-password", put(compat::user_reset_password))
        .route("/api/user/tfa/totp/enable", post(compat::tfa_enable))
        .route("/api/user/tfa/totp/verify", post(compat::tfa_verify))
        .route("/api/user/tfa/totp/verify-user", post(compat::tfa_verify_user))
        .route("/api/user/tfa/totp/backup-codes", get(compat::tfa_backup_codes))
        .route("/api/user/tfa/totp/disable", put(compat::tfa_disable))
        .route("/api/user/tfa/totp/enforce", put(compat::tfa_enforce))
        .route("/api/tokens", get(compat::tokens_list).post(compat::tokens_create))
        .route("/api/tokens/{id}", delete(compat::tokens_delete))
        .route("/api/groups", get(compat::groups_list))
        .route("/api/group", post(compat::group_create).put(compat::group_update))
        .route("/api/delete-groups", put(compat::delete_groups))
        .route("/api/user-groups/{guid}", get(compat::user_group_get).post(compat::user_group_add))
        .route("/api/device-groups/{guid}", get(compat::device_group_get).post(compat::device_group_add))
        .route("/api/device-groups/{guid}/devices", delete(compat::device_group_remove))
        .route("/api/peer", put(compat::peer_update))
        .route("/api/enable-peers", put(compat::enable_peers))
        .route("/api/devices", delete(compat::devices_delete_batch))
        .route("/api/devices/note", put(compat::devices_note))
        .route("/api/devices/{guid}", delete(compat::device_delete_one))
        .route("/api/strategies", get(compat::strategies_list))
        .route("/api/strategies/assign", post(compat::strategies_assign))
        .route("/api/strategy", get(compat::strategy_get).put(compat::strategy_update))
        .route("/api/strategy/status", put(compat::strategy_status))
        .route("/api/strategy/op", put(compat::strategy_op))
        .route("/api/strategy/options", get(compat::strategy_options))
        .route("/api/admin-roles", get(compat::admin_roles_list).post(compat::admin_role_create).delete(compat::admin_role_delete_root))
        .route("/api/admin-roles/{guid}", get(compat::admin_role_get).put(compat::admin_role_update).delete(compat::admin_role_delete_path))
        .route("/api/admin-roles/{guid}/users", post(compat::admin_role_users_add).delete(compat::admin_role_users_remove))
        .route("/api/control-roles", get(compat::control_roles_list).post(compat::control_role_create).delete(compat::control_role_delete_root))
        .route("/api/control-roles/enable", put(compat::control_role_enable))
        .route("/api/control-roles/users", delete(compat::control_role_users_remove_root))
        .route("/api/control-roles/{guid}", get(compat::control_role_get).put(compat::control_role_update).delete(compat::control_role_delete_path))
        .route("/api/control-roles/{guid}/users", post(compat::control_role_users_add).delete(compat::control_role_users_remove))
        .route("/api/settings", put(compat::settings_put))
        .route("/api/team/info", get(compat::team_info_get).put(compat::team_info_put))
        .route("/api/smtp/validate", post(compat::smtp_validate))
        .route("/api/keypair", get(compat::keypair_get).post(compat::keypair_reset).put(compat::keypair_put))
        .route("/api/geo", get(compat::geo_list).put(compat::geo_put).delete(compat::geo_delete))
        .route("/api/geofile", get(compat::geofile_get))
        .route("/api/execute", post(compat::execute))
        .route("/api/oidc/settings", get(compat::oidc_settings_get).put(compat::oidc_settings_put))
        .route("/api/oidc/settings/reorder", post(compat::oidc_settings_reorder))
        .route("/api/oidc/settings/{name}", delete(compat::oidc_settings_delete))
        .route("/api/oidc/login-options", get(compat::oidc_login_options))
        .route("/api/oidc/link", post(compat::oidc_link))
        .route("/api/invite", post(compat::invite))
        .route("/api/reinvite", post(compat::reinvite))
        .route("/api/ab/rules", get(compat::ab_rules_list).delete(compat::ab_rules_delete))
        .route("/api/ab/rule", post(compat::ab_rule_add).patch(compat::ab_rule_update))
        .route("/api/ab/password", put(compat::ab_peers_password))
        .route("/api/ab/peers/note", put(compat::ab_peers_note))
        .route("/api/ab/peers/tag", put(compat::ab_peers_tag))
        .route("/api/ab/peer/guid/{ab}", delete(compat::ab_peers_delete_by_guid))
        .route("/api/ab/bin/restore/{ab}", put(compat::ab_bin_restore_compat))
        .route("/api/ab/bin/empty/{ab}", delete(compat::ab_bin_empty_compat))
        .route("/api/ab/bin/guid/{ab}", delete(compat::ab_bin_delete_compat))
        .route("/api/ab/bin/{ab}", delete(compat::ab_bin_delete_compat))
        .route("/api/ab/shared/add", post(compat::ab_shared_add))
        .route("/api/ab/shared/update/profile", put(compat::ab_shared_update))
        .route("/api/ab/shared/profile/{ab}", get(compat::ab_shared_profile_get))
        .route("/api/ab/shared", delete(compat::ab_shared_delete))
        .route("/api/custom-clients", get(compat::custom_clients_list).post(compat::custom_client_create))
        .route("/api/custom-clients/version", get(compat::custom_clients_version))
        .route("/api/custom-clients/{guid}", get(compat::custom_client_get).patch(compat::custom_client_update).delete(compat::custom_client_delete))
        .route("/api/custom-clients/{guid}/{action}", post(compat::custom_client_action))
        // ---- misc ----
        .route("/api/version", get(api_auth::version))
        .route("/api/health", get(api_auth::health))
        // ---- admin API (web console) ----
        .route("/admin/api/overview", get(admin::overview))
        .route("/admin/api/devices", get(admin::devices))
        .route("/admin/api/devices/{id}", get(admin::device_get).put(admin::device_update).delete(admin::device_delete))
        .route("/admin/api/devices/{id}/action", post(admin::device_action))
        .route("/admin/api/users", get(admin::users).post(admin::user_create))
        .route("/admin/api/users/{id}", put(admin::user_update).delete(admin::user_delete))
        .route("/admin/api/users/{id}/password", post(admin::user_password))
        .route("/admin/api/users/{id}/tfa", post(admin::user_tfa))
        .route("/admin/api/device-groups", get(admin::groups).post(admin::group_create))
        .route("/admin/api/device-groups/{id}", put(admin::group_update).delete(admin::group_delete))
        .route("/admin/api/strategies", get(admin::strategies).post(admin::strategy_create))
        .route("/admin/api/strategies/{id}", put(admin::strategy_update).delete(admin::strategy_delete))
        .route("/admin/api/ab-profiles", get(admin::ab_profiles).post(admin::ab_profile_create))
        .route("/admin/api/ab-profiles/{guid}", put(admin::ab_profile_update).delete(admin::ab_profile_delete))
        .route("/admin/api/ab-profiles/{guid}/grants", post(admin::ab_grant_add))
        .route("/admin/api/ab-profiles/{guid}/grants/{user_id}", delete(admin::ab_grant_delete))
        .route("/admin/api/audits", get(admin::audits))
        .route("/admin/api/records", get(admin::records))
        .route("/admin/api/records/{id}", delete(admin::record_delete))
        .route("/admin/api/records/{id}/download", get(admin::record_download))
        .route("/admin/api/settings", get(admin::settings_get).put(admin::settings_put))
        .route("/admin/api/oidc", get(admin::oidc_list).post(admin::oidc_create))
        .route("/admin/api/oidc/{id}", put(admin::oidc_update).delete(admin::oidc_delete))
        .route("/admin/api/api-tokens", get(admin::api_tokens).post(admin::api_token_create))
        .route("/admin/api/api-tokens/{id}", delete(admin::api_token_delete))
        .route("/admin/api/client-gen", post(admin::client_gen))
        .route("/admin/api/me", get(admin::me))
        .route("/admin/api/roles", get(admin::roles).post(admin::role_create))
        .route("/admin/api/roles/{id}", put(admin::role_update).delete(admin::role_delete))
        .route("/admin/api/invites", post(admin::invite_create))
        .route("/admin/api/smtp/test", post(admin::smtp_test))
        .route("/admin/api/user-groups", get(admin::user_groups).post(admin::user_group_create))
        .route("/admin/api/user-groups/{id}", put(admin::user_group_update).delete(admin::user_group_delete))
        .route("/admin/api/user-groups/{id}/members", post(admin::user_group_add_member))
        .route("/admin/api/user-groups/{id}/members/{user_id}", delete(admin::user_group_remove_member))
        .route("/admin/api/user-groups/{id}/device-groups", post(admin::user_group_add_devgroup))
        .route("/admin/api/user-groups/{id}/device-groups/{gid}", delete(admin::user_group_remove_devgroup))
        .route("/admin/api/users/{id}/sessions", get(admin::user_sessions))
        .route("/admin/api/users/{id}/sessions/delete", post(admin::user_session_delete))
        .route("/admin/api/users/{id}/logout-all", post(admin::user_logout_all))
        .route("/admin/api/ab-bin", get(admin::ab_bin_list).delete(admin::ab_bin_clear))
        .route("/admin/api/ab-bin/restore", post(admin::ab_bin_restore))
        .route("/admin/api/custom-clients", get(admin::custom_clients).post(admin::custom_client_create))
        .route("/admin/api/custom-clients/{id}", put(admin::custom_client_update).delete(admin::custom_client_delete))
        .route("/admin/api/custom-clients/{id}/render", post(admin::custom_client_render))
        .route("/admin/api/backup", get(admin::backup))
        .route("/admin/api/team-info", get(admin::team_info))
        .route("/admin/api/geoip/status", get(admin::geoip_status))
        .route("/admin/api/geoip/update", post(admin::geoip_update))
        .route("/admin/api/geoip/upload", post(admin::geoip_upload))
        .fallback(api_not_found)
        .with_state(pool)
        .layer(DefaultBodyLimit::max(32 * 1024 * 1024));
    // CORS is closed by default (native clients and the same-origin console do not need it).
    // Opt in with PRO_CORS_ORIGINS="https://a.example,https://b.example" (or "*" for any).
    match cors_layer() {
        Some(cors) => router.layer(cors),
        None => router,
    }
}

fn cors_layer() -> Option<CorsLayer> {
    let raw = std::env::var("PRO_CORS_ORIGINS").unwrap_or_default();
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if raw == "*" {
        log::warn!("PRO_CORS_ORIGINS=* — CORS is fully permissive (not recommended)");
        return Some(CorsLayer::permissive());
    }
    let mut origins: Vec<axum::http::HeaderValue> = Vec::new();
    for o in raw.split(',').map(str::trim).filter(|x| !x.is_empty()) {
        match o.parse() {
            Ok(v) => origins.push(v),
            Err(_) => log::warn!("ignoring invalid CORS origin: {o}"),
        }
    }
    if origins.is_empty() {
        return None;
    }
    Some(
        CorsLayer::new()
            .allow_origin(AllowOrigin::list(origins))
            .allow_methods(Any)
            .allow_headers(Any),
    )
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().collect();
    let get_opt = |name: &str| -> Option<String> {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
    };
    let port: u16 = get_opt("--port")
        .or_else(|| std::env::var("PRO_PORT").ok())
        .unwrap_or_else(|| "21114".to_string())
        .parse()?;
    let host = get_opt("--host")
        .or_else(|| std::env::var("PRO_HOST").ok())
        .unwrap_or_else(|| "0.0.0.0".to_string());
    let data_dir = PathBuf::from(
        get_opt("--data")
            .or_else(|| std::env::var("PRO_DATA_DIR").ok())
            .unwrap_or_else(|| "data".to_string()),
    );
    std::fs::create_dir_all(&data_dir)?;
    let records_dir = data_dir.join("records");
    std::fs::create_dir_all(&records_dir)?;
    util::set_records_dir(records_dir);
    util::set_webui_dir(data_dir.join("webui"));
    let db_path = data_dir.join("pro.db");
    let pool = db::init(db_path.to_str().unwrap_or("data/pro.db")).await?;
    // Housekeeping task: audit retention (AUDIT_RETENTION_DAYS) + stale ephemeral rows.
    {
        let bg = pool.clone();
        tokio::spawn(async move {
            loop {
                let days: i64 = crate::model::setting(&bg, "audit_retention_days")
                    .await
                    .unwrap_or_default()
                    .trim()
                    .parse()
                    .unwrap_or(0)
                    .clamp(0, 3650);
                let t = crate::util::now();
                if days > 0 {
                    let _ = sqlx::query("DELETE FROM audits WHERE ts < ?")
                        .bind(t - days * 86400)
                        .execute(&bg)
                        .await;
                }
                let _ = sqlx::query("DELETE FROM audit_nonces WHERE ts < ?").bind(t - 600).execute(&bg).await;
                let _ = sqlx::query("DELETE FROM tfa_pending WHERE created_at < ?").bind(t - 3600).execute(&bg).await;
                let _ = sqlx::query("DELETE FROM oidc_pending WHERE created_at < ?").bind(t - 7200).execute(&bg).await;
                let _ = sqlx::query("DELETE FROM invites WHERE expires_at < ?").bind(t).execute(&bg).await;
                tokio::time::sleep(std::time::Duration::from_secs(600)).await;
            }
        });
    }
    let internal_secret_set = !crate::model::setting(&pool, "internal_secret").await.unwrap_or_default().is_empty()
        || std::env::var("PRO_INTERNAL_SECRET").map(|s| !s.is_empty()).unwrap_or(false);
    if !internal_secret_set {
        log::warn!("internal gateway secret is NOT configured (settings 'internal_secret' or env PRO_INTERNAL_SECRET): /api/internal/hbbs/check accepts requests without X-Pro-Secret");
    }
    let addr: SocketAddr = format!("{host}:{port}").parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    log::info!("rustdesk-pro v{} listening on http://{addr} (web console: / , client API base: http://{addr})", env!("CARGO_PKG_VERSION"));
    log::info!("data dir: {}", data_dir.display());
    axum::serve(listener, app(pool).into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}

//! Optional gateway to the rustdesk-pro control plane (PRO_API_URL env, PRO_API_SECRET header).
//! When configured, hbbs asks the control plane whether a device may register
//! (DEPLOYMENT_REQUIRED / DISABLE_NEW_DEVICE / ID change) and whether a controller may punch
//! to a target (ACCESS_REQUIRE_LOGIN / ONLY_ADMIN_ACCESS_UNASSIGNED / control-role scoping).
//! Fails open (OSS behaviour) whenever the control plane is unreachable.
use hbb_common::log;
use std::sync::OnceLock;
use std::time::Duration;

pub enum RegisterGate {
    Allow,
    NotDeployed,
    Reject,
}

fn api_url() -> Option<String> {
    let u = std::env::var("PRO_API_URL").unwrap_or_default();
    let u = u.trim().trim_end_matches('/').to_string();
    if u.is_empty() {
        None
    } else {
        Some(u)
    }
}

fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_millis(1500))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

async fn call(op: &str, mut body: serde_json::Value) -> Option<serde_json::Value> {
    let base = api_url()?;
    if let Some(obj) = body.as_object_mut() {
        obj.insert("op".into(), serde_json::Value::String(op.into()));
    }
    let secret = std::env::var("PRO_API_SECRET").unwrap_or_default();
    let url = format!("{base}/api/internal/hbbs/check");
    match client()
        .post(&url)
        .header("X-Pro-Secret", secret)
        .json(&body)
        .send()
        .await
    {
        Ok(resp) => match resp.json::<serde_json::Value>().await {
            Ok(v) => Some(v),
            Err(e) => {
                log::warn!("pro_gate: bad json from control plane: {e}");
                None
            }
        },
        Err(e) => {
            log::debug!("pro_gate: control plane unreachable: {e}");
            None
        }
    }
}

pub async fn register_pk_gate(id: &str, uuid_b64: &str, old_id: &str) -> RegisterGate {
    if api_url().is_none() {
        return RegisterGate::Allow;
    }
    let body = serde_json::json!({"id": id, "uuid": uuid_b64, "old_id": old_id});
    match call("register_pk", body).await {
        Some(v) => match v.get("result").and_then(|x| x.as_str()).unwrap_or("ok") {
            "not_deployed" => RegisterGate::NotDeployed,
            "reject" => RegisterGate::Reject,
            _ => RegisterGate::Allow,
        },
        None => RegisterGate::Allow,
    }
}

/// Returns Some(reason) when the control plane denies the punch.
pub async fn punch_denied(from_id: &str, to_id: &str) -> Option<String> {
    if api_url().is_none() {
        return None;
    }
    let body = serde_json::json!({"from_id": from_id, "to_id": to_id});
    match call("punch", body).await {
        Some(v) => {
            if v.get("result").and_then(|x| x.as_str()) == Some("deny") {
                let reason = v
                    .get("reason")
                    .and_then(|x| x.as_str())
                    .unwrap_or("Access denied by server policy")
                    .to_string();
                Some(reason)
            } else {
                None
            }
        }
        None => None,
    }
}

/// Geo relay selection: ask the control plane for a relay override for this client IP
/// (relay_rules [{cidr, relay}]). Returns None when no rule matches.
pub async fn choose_relay(ip: &str, default_relay: &str) -> Option<String> {
    if api_url().is_none() {
        return None;
    }
    let _ = default_relay;
    let body = serde_json::json!({"ip": ip});
    match call("relay", body).await {
        Some(v) => {
            let r = v.get("relay").and_then(|x| x.as_str()).unwrap_or("");
            if r.is_empty() {
                None
            } else {
                Some(r.to_string())
            }
        }
        None => None,
    }
}

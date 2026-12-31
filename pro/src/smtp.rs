//! SMTP mailer (settings key `smtp`: {host, port, username, password, from, encryption}).
//! encryption: "none" | "starttls" (default) | "tls".
use crate::util::{si, sv};
use lettre::message::Mailbox;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde_json::Value;
use sqlx::SqlitePool;

pub fn sanitize(v: Value) -> Value {
    let mut v = v;
    if v.get("password").and_then(|x| x.as_str()).map(|s| !s.is_empty()).unwrap_or(false) {
        v["password"] = Value::String("********".into());
    }
    v
}

pub async fn send(pool: &SqlitePool, to: &str, subject: &str, text: &str) -> Result<(), String> {
    let cfg = crate::model::json_setting(pool, "smtp").await;
    let host = sv(&cfg, "host").trim().to_string();
    if host.is_empty() {
        return Err("SMTP is not configured".into());
    }
    let port = {
        let p = si(&cfg, "port");
        if p > 0 { p as u16 } else { 587 }
    };
    let username = sv(&cfg, "username");
    let password = sv(&cfg, "password");
    let from_addr = {
        let f = sv(&cfg, "from").trim().to_string();
        if f.is_empty() { username.clone() } else { f }
    };
    let enc = sv(&cfg, "encryption");
    let from: Mailbox = from_addr.parse().map_err(|e| format!("invalid from address: {e}"))?;
    let to_mb: Mailbox = to.parse().map_err(|e| format!("invalid recipient: {e}"))?;
    let email = Message::builder()
        .from(from)
        .to(to_mb)
        .subject(subject)
        .body(text.to_string())
        .map_err(|e| format!("build mail: {e}"))?;
    let mut builder = match enc.as_str() {
        "none" => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&host).port(port),
        "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&host)
            .map_err(|e| format!("smtp tls: {e}"))?
            .port(port),
        _ => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&host)
            .map_err(|e| format!("smtp starttls: {e}"))?
            .port(port),
    };
    if !username.is_empty() {
        builder = builder.credentials(Credentials::new(username.clone(), password.clone()));
    }
    let transport = builder.build();
    transport.send(email).await.map_err(|e| format!("smtp send: {e}"))?;
    Ok(())
}

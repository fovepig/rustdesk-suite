//! Minimal RFC 6238 TOTP (HMAC-SHA1, 30s, 6 digits) + base32 helpers.
use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha1::Sha1;

type HmacSha1 = Hmac<Sha1>;

pub fn new_secret() -> Vec<u8> {
    let mut b = vec![0u8; 20];
    rand::thread_rng().fill_bytes(&mut b);
    b
}

pub fn base32(secret: &[u8]) -> String {
    BASE32_NOPAD.encode(secret)
}

pub fn from_base32(s: &str) -> Option<Vec<u8>> {
    let cleaned: String = s
        .trim()
        .trim_end_matches('=')
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    BASE32_NOPAD.decode(cleaned.as_bytes()).ok()
}

pub fn code(secret: &[u8], unix_ts: u64) -> String {
    let counter = unix_ts / 30;
    let mut mac = HmacSha1::new_from_slice(secret).expect("hmac key");
    mac.update(&counter.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[19] & 0x0f) as usize;
    let bin = (((h[off] & 0x7f) as u32) << 24)
        | ((h[off + 1] as u32) << 16)
        | ((h[off + 2] as u32) << 8)
        | (h[off + 3] as u32);
    format!("{:06}", bin % 1_000_000)
}

/// Verify with ±1 step skew (90s window).
pub fn verify(secret: &[u8], input: &str) -> bool {
    let input = input.trim();
    if input.len() != 6 || !input.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    let now = chrono::Utc::now().timestamp() as u64;
    for step in [-1i64, 0, 1] {
        let t = (now as i64 + step * 30) as u64;
        if code(secret, t) == input {
            return true;
        }
    }
    false
}

pub fn otpauth_uri(issuer: &str, account: &str, secret: &[u8]) -> String {
    let label = format!("{}:{}", issuer, account);
    format!(
        "otpauth://totp/{}?secret={}&issuer={}&algorithm=SHA1&digits=6&period=30",
        urlencoding::encode(&label),
        base32(secret),
        urlencoding::encode(issuer)
    )
}

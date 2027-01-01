//! Resolve the real client IP used for rate limiting.
//! Mirrors the hbbs 1.1.17 model (IP_HEADER / TRUSTED_PROXY_CIDRS): a forwarding header
//! (X-Real-IP, then X-Forwarded-For by default) is honoured only when the TCP peer is inside
//! `trusted_proxies` (settings key; default `local` = loopback + private + link-local + CGNAT).
//! In a list the client is the right-most address that is not a trusted proxy, or the
//! left-most one when they all are.
use crate::model::setting;
use axum::http::HeaderMap;
use sqlx::SqlitePool;
use std::net::{IpAddr, SocketAddr};

const LOCAL_CIDRS: &[&str] = &[
    "127.0.0.0/8",
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "169.254.0.0/16",
    "100.64.0.0/10",
    "::1/128",
    "fc00::/7",
    "fe80::/10",
];

#[derive(Clone, Copy)]
struct Cidr {
    base: IpAddr,
    bits: u32,
}

impl Cidr {
    fn parse(s: &str) -> Option<Self> {
        let (addr, bits) = match s.split_once('/') {
            Some((a, b)) => (a, Some(b.parse::<u32>().ok()?)),
            None => (s, None),
        };
        let base: IpAddr = addr.parse().ok()?;
        let max = if base.is_ipv4() { 32 } else { 128 };
        let bits = bits.unwrap_or(max);
        if bits > max {
            return None;
        }
        Some(Self { base: base.to_canonical(), bits })
    }

    fn contains(&self, ip: IpAddr) -> bool {
        match (self.base, ip.to_canonical()) {
            (IpAddr::V4(a), IpAddr::V4(b)) => {
                if self.bits == 0 {
                    return true;
                }
                let mask = u32::MAX << (32 - self.bits);
                (u32::from(a) & mask) == (u32::from(b) & mask)
            }
            (IpAddr::V6(a), IpAddr::V6(b)) => {
                if self.bits == 0 {
                    return true;
                }
                let mask = u128::MAX << (128 - self.bits);
                (u128::from(a) & mask) == (u128::from(b) & mask)
            }
            _ => false,
        }
    }
}

pub async fn resolve(pool: &SqlitePool, headers: &HeaderMap, peer: IpAddr) -> IpAddr {
    let header_setting = setting(pool, "ip_header").await.unwrap_or_default();
    let header_setting = header_setting.trim().to_lowercase();
    let names: Vec<String> = if header_setting.is_empty() {
        vec!["x-real-ip".to_string(), "x-forwarded-for".to_string()]
    } else if header_setting == "none" {
        Vec::new()
    } else {
        vec![header_setting]
    };
    if names.is_empty() {
        return peer.to_canonical();
    }
    let proxies_setting = setting(pool, "trusted_proxies").await.unwrap_or_default();
    let mut cidrs: Vec<Cidr> = Vec::new();
    let entries: Vec<&str> = if proxies_setting.trim().is_empty() {
        vec!["local"]
    } else {
        proxies_setting.split(',').map(str::trim).filter(|x| !x.is_empty()).collect()
    };
    for e in entries {
        if e.eq_ignore_ascii_case("local") {
            for c in LOCAL_CIDRS {
                if let Some(ci) = Cidr::parse(c) {
                    cidrs.push(ci);
                }
            }
        } else if let Some(ci) = Cidr::parse(e) {
            cidrs.push(ci);
        } else {
            log::debug!("ignoring invalid trusted_proxies entry: {e}");
        }
    }
    let trusted = |ip: IpAddr| cidrs.iter().any(|c| c.contains(ip));
    let peer = peer.to_canonical();
    if !trusted(peer) {
        return peer;
    }
    for name in &names {
        let mut values: Vec<&axum::http::HeaderValue> = headers.get_all(name.as_str()).iter().collect();
        if values.is_empty() {
            continue;
        }
        values.reverse();
        let mut client = peer;
        for v in values {
            for entry in v.as_bytes().rsplit(|b| *b == b',') {
                let entry = std::str::from_utf8(entry).unwrap_or_default().trim();
                let ip = entry
                    .parse::<IpAddr>()
                    .ok()
                    .or_else(|| entry.parse::<SocketAddr>().ok().map(|s| s.ip()));
                let Some(ip) = ip else {
                    return client;
                };
                let ip = ip.to_canonical();
                client = ip;
                if !trusted(ip) {
                    return ip;
                }
            }
        }
        return client;
    }
    peer
}

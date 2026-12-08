//! Per-address stream cap: one client can't take the whole `MAX_SESSIONS` pool.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};

use axum::http::HeaderMap;

pub struct IpSlots {
    max: usize,
    used: Mutex<HashMap<IpAddr, usize>>,
}

/// Held for the life of one stream; frees the slot on drop.
pub struct IpSlot {
    slots: Arc<IpSlots>,
    ip: IpAddr,
}

impl IpSlots {
    pub fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            max,
            used: Mutex::default(),
        })
    }

    /// None when `ip` already holds `max` streams.
    pub fn take(self: &Arc<Self>, ip: IpAddr) -> Option<IpSlot> {
        let mut used = self.lock();
        let n = used.entry(ip).or_default();
        if *n >= self.max {
            return None;
        }
        *n += 1;
        Some(IpSlot {
            slots: self.clone(),
            ip,
        })
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<IpAddr, usize>> {
        self.used.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for IpSlot {
    fn drop(&mut self) {
        let mut used = self.slots.lock();
        if let Some(n) = used.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                used.remove(&self.ip);
            }
        }
    }
}

/// The client's address. Behind a proxy (`trust_proxy`) it is the last `X-Forwarded-For`
/// entry: the one the proxy itself appended, so a client can't spoof it by sending its own.
pub fn client_ip(peer: SocketAddr, headers: &HeaderMap, trust_proxy: bool) -> IpAddr {
    let forwarded = || {
        headers
            .get_all("x-forwarded-for")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .next_back()?
            .trim()
            .parse()
            .ok()
    };
    trust_proxy.then(forwarded).flatten().unwrap_or(peer.ip())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(1, 2, 3, 4));
    const B: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(5, 6, 7, 8));

    #[test]
    fn caps_per_address_and_frees_on_drop() {
        let slots = IpSlots::new(2);
        let (a1, _a2) = (slots.take(A).unwrap(), slots.take(A).unwrap());
        assert!(slots.take(A).is_none(), "third from A refused");
        assert!(slots.take(B).is_some(), "other addresses unaffected");
        drop(a1);
        assert!(slots.take(A).is_some(), "slot freed");
    }

    #[test]
    fn forwarded_for_only_when_trusted_and_last_entry_wins() {
        let peer: SocketAddr = "10.0.0.9:5000".parse().unwrap();
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "9.9.9.9, 1.2.3.4".parse().unwrap());
        assert_eq!(client_ip(peer, &h, true), A);
        assert_eq!(client_ip(peer, &h, false), peer.ip());
        h.insert("x-forwarded-for", "garbage".parse().unwrap());
        assert_eq!(client_ip(peer, &h, true), peer.ip());
    }
}

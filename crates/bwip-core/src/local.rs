//! Ce que la machine sait d'elle-même : résolveur DNS, interface de sortie, VPN probable.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::model::Dns;

/// Préfixes d'interfaces de tunnel (WireGuard, OpenVPN, Tailscale, utun macOS, PPP…).
const TUNNEL_PREFIXES: [&str; 10] = ["tun", "tap", "wg", "utun", "tailscale", "ppp", "ipsec", "zt", "nordlynx", "proton"];

/// Nom d'interface qui ressemble à un tunnel VPN.
pub fn looks_like_vpn(interface: &str) -> bool {
    let name = interface.to_ascii_lowercase();
    TUNNEL_PREFIXES.iter().any(|p| name.starts_with(p)) || name.contains("vpn") || name.contains("wireguard")
}

/// Interface et adresse locale qui servent à joindre `server` (aucun paquet n'est envoyé).
pub fn route_to(server: IpAddr) -> Option<(String, IpAddr)> {
    let bind: SocketAddr = if server.is_ipv4() { "0.0.0.0:0".parse().ok()? } else { "[::]:0".parse().ok()? };
    let sock = UdpSocket::bind(bind).ok()?;
    sock.connect(SocketAddr::new(server, 443)).ok()?;
    let local = sock.local_addr().ok()?.ip();
    let iface = if_addrs::get_if_addrs().ok()?.into_iter().find(|i| i.ip() == local)?;
    Some((iface.name, local))
}

/// Première IPv4 de `host`, pour les sondes ICMP.
pub async fn ipv4_of(host: &str) -> Option<Ipv4Addr> {
    tokio::net::lookup_host((host, 443)).await.ok()?.find_map(|a| match a.ip() {
        IpAddr::V4(v4) => Some(v4),
        IpAddr::V6(_) => None,
    })
}

/// Résolveur lu dans la configuration système, quand elle est lisible.
fn system_resolver() -> Option<String> {
    #[cfg(unix)]
    {
        let conf = std::fs::read_to_string("/etc/resolv.conf").ok()?;
        let ns = conf.lines().find_map(|l| l.trim().strip_prefix("nameserver"))?.trim().to_string();
        Some(if ns == "127.0.0.53" { format!("systemd-resolved {ns}") } else { ns })
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Temps de résolution : un nom jamais demandé (pas de cache possible), puis `host`.
pub async fn dns(host: &str) -> Dns {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) ^ std::process::id();
    let cold_name = format!("bwip-{nonce:08x}.cloudflare.com");
    let start = Instant::now();
    // Le nom n'existe pas : l'échec est attendu, seul le temps compte.
    let _ = tokio::net::lookup_host((cold_name.as_str(), 443)).await;
    let cold_ms = start.elapsed().as_secs_f64() * 1e3;
    let start = Instant::now();
    let warm_ms = tokio::net::lookup_host((host, 443)).await.ok().map(|_| start.elapsed().as_secs_f64() * 1e3);
    Dns { cold_ms, warm_ms, resolver: system_resolver() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunnel_names_are_vpn() {
        for name in ["wg0", "tun0", "utun3", "tailscale0", "NordLynx", "ProtonVPN"] {
            assert!(looks_like_vpn(name), "{name}");
        }
        for name in ["eth0", "enp3s0", "wlan0", "en0", "Wi-Fi", "Ethernet"] {
            assert!(!looks_like_vpn(name), "{name}");
        }
    }

    #[test]
    fn route_to_loopback_finds_loopback_interface() {
        let (name, ip) = route_to("127.0.0.1".parse().unwrap()).expect("route locale");
        assert!(ip.is_loopback());
        assert!(!name.is_empty());
    }
}

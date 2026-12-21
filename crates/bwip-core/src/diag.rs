//! Perte de paquets, traceroute et MTU, à partir de sondes ICMP.
//!
//! Les algorithmes ne dépendent que du trait [`Probe`] : on les teste avec un faux réseau.

use std::io;
use std::net::Ipv4Addr;
use std::time::Duration;

use bwip_net::{HEADERS, Outcome, ProbeOpts, Prober, Reply};

use crate::model::{Hop, Loss, Mtu};
use crate::stats::stats;

pub trait Probe {
    fn probe(&mut self, opts: &ProbeOpts) -> io::Result<Reply>;
}

impl Probe for Prober {
    fn probe(&mut self, opts: &ProbeOpts) -> io::Result<Reply> {
        Prober::probe(self, opts)
    }
}

pub const LOSS_PROBES: u32 = 50;
const LOSS_GAP: Duration = Duration::from_millis(20);
const MAX_HOPS: u8 = 30;
const SILENT_HOPS_STOP: u32 = 5;
const MIN_MTU: u16 = 576;
const ETHERNET_MTU: u16 = 1500;

/// Sans aucune réponse après ces échos, la cible filtre le ping : ce n'est pas de la perte.
const FILTERED_AFTER: u32 = 5;

/// Envoie `count` échos espacés et compte les réponses.
pub fn loss(p: &mut impl Probe, count: u32, timeout: Duration) -> io::Result<Loss> {
    let mut rtts = Vec::new();
    for i in 0..count {
        if i == FILTERED_AFTER && rtts.is_empty() {
            return Err(io::Error::other("la cible ne répond pas au ping (pare-feu ou réseau filtré)"));
        }
        let r = p.probe(&ProbeOpts { timeout, ..Default::default() })?;
        if r.outcome == Outcome::Echo {
            rtts.push(r.rtt.as_secs_f64() * 1e3);
        }
        if i + 1 < count {
            std::thread::sleep(LOSS_GAP);
        }
    }
    let received = rtts.len() as u32;
    Ok(Loss {
        sent: count,
        received,
        percent: if count == 0 { 0.0 } else { f64::from(count - received) * 100.0 / f64::from(count) },
        rtt: stats(&rtts),
    })
}

/// Reconstruit le chemin saut par saut ; `on_hop` reçoit chaque saut dès qu'il est connu.
pub fn trace(p: &mut impl Probe, timeout: Duration, mut on_hop: impl FnMut(&Hop)) -> io::Result<Vec<Hop>> {
    let mut hops = Vec::new();
    let mut silent = 0;
    for ttl in 1..=MAX_HOPS {
        // Deux essais : un routeur limite souvent ses réponses ICMP.
        let mut reply = p.probe(&ProbeOpts { ttl, timeout, ..Default::default() })?;
        if reply.outcome == Outcome::Timeout {
            reply = p.probe(&ProbeOpts { ttl, timeout, ..Default::default() })?;
        }
        let rtt = Some(reply.rtt.as_secs_f64() * 1e3);
        let hop = match reply.outcome {
            Outcome::Echo => Hop { ttl, addr: None, rtt_ms: rtt, reached: true },
            Outcome::TtlExceeded(a) | Outcome::Unreachable(a) => Hop { ttl, addr: Some(a.to_string()), rtt_ms: rtt, reached: false },
            Outcome::FragNeeded { .. } | Outcome::Timeout => Hop { ttl, addr: None, rtt_ms: None, reached: false },
        };
        silent = if hop.rtt_ms.is_none() { silent + 1 } else { 0 };
        let done = hop.reached || matches!(reply.outcome, Outcome::Unreachable(_));
        on_hop(&hop);
        hops.push(hop);
        if done || silent >= SILENT_HOPS_STOP {
            break;
        }
    }
    // Les sauts muets en fin de liste n'apportent rien.
    while hops.last().is_some_and(|h| h.rtt_ms.is_none()) {
        hops.pop();
    }
    if hops.is_empty() {
        return Err(io::Error::other("aucun routeur ne répond (pare-feu ou réseau filtré)"));
    }
    Ok(hops)
}

/// `Some(true)` si le paquet de `size` octets passe avec « ne pas fragmenter », `Some(false)` s'il
/// est refusé, avec le MTU annoncé quand un routeur le donne.
fn fits(p: &mut impl Probe, size: u16, timeout: Duration) -> io::Result<(bool, Option<u16>)> {
    for _ in 0..2 {
        let r = p.probe(&ProbeOpts { size, dont_fragment: true, timeout, ..Default::default() })?;
        match r.outcome {
            Outcome::Echo => return Ok((true, None)),
            Outcome::FragNeeded { mtu } => return Ok((false, mtu)),
            // Silence : perte ou trou noir ; on réessaie une fois avant de conclure.
            _ => {}
        }
    }
    Ok((false, None))
}

/// Plus grand paquet qui traverse le chemin sans fragmentation.
pub fn mtu(p: &mut impl Probe, timeout: Duration) -> io::Result<Option<Mtu>> {
    let (ok, announced) = fits(p, ETHERNET_MTU, timeout)?;
    if ok {
        return Ok(Some(Mtu { bytes: ETHERNET_MTU, announced: false }));
    }
    if let Some(m) = announced.filter(|m| (MIN_MTU..ETHERNET_MTU).contains(m))
        && fits(p, m, timeout)?.0
    {
        return Ok(Some(Mtu { bytes: m, announced: true }));
    }
    // Recherche dichotomique entre le minimum IPv4 et 1500.
    if !fits(p, MIN_MTU, timeout)?.0 {
        return Ok(None);
    }
    let (mut lo, mut hi) = (MIN_MTU, ETHERNET_MTU - 1);
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if fits(p, mid, timeout)?.0 { lo = mid } else { hi = mid - 1 }
    }
    Ok(Some(Mtu { bytes: lo.max(HEADERS), announced: false }))
}

/// Ouvre un sondeur, ou dit pourquoi c'est impossible (affiché tel quel).
pub fn open(target: Ipv4Addr) -> Result<Prober, String> {
    Prober::new(target).map_err(|e| match e.kind() {
        io::ErrorKind::PermissionDenied => {
            "le système refuse le ping sans droits (sous Linux : sysctl net.ipv4.ping_group_range)".to_string()
        }
        io::ErrorKind::Unsupported => "sondes ICMP non prises en charge sur cet OS".to_string(),
        _ => format!("sonde ICMP impossible : {e}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Faux chemin : routeurs aux TTL 1..=n-1, cible au TTL n, MTU du chemin `path_mtu`.
    struct FakeNet {
        target_ttl: u8,
        silent: Vec<u8>,
        path_mtu: u16,
        announce: bool,
        drop_every: Option<u32>,
        sent: u32,
    }

    impl Probe for FakeNet {
        fn probe(&mut self, o: &ProbeOpts) -> io::Result<Reply> {
            self.sent += 1;
            let rtt = Duration::from_millis(u64::from(o.ttl.min(self.target_ttl)) * 2);
            let outcome = if self.drop_every.is_some_and(|k| self.sent.is_multiple_of(k)) {
                Outcome::Timeout
            } else if o.dont_fragment && o.size > self.path_mtu {
                if self.announce { Outcome::FragNeeded { mtu: Some(self.path_mtu) } } else { Outcome::Timeout }
            } else if o.ttl >= self.target_ttl {
                Outcome::Echo
            } else if self.silent.contains(&o.ttl) {
                Outcome::Timeout
            } else {
                Outcome::TtlExceeded(Ipv4Addr::new(10, 0, 0, o.ttl))
            };
            Ok(Reply { outcome, rtt })
        }
    }

    fn net() -> FakeNet {
        FakeNet { target_ttl: 7, silent: vec![3, 5], path_mtu: 1500, announce: true, drop_every: None, sent: 0 }
    }

    const T: Duration = Duration::from_millis(10);

    #[test]
    fn trace_reaches_target_and_keeps_silent_hops() {
        let mut seen = 0;
        let hops = trace(&mut net(), T, |_| seen += 1).unwrap();
        assert_eq!(hops.len(), 7);
        assert_eq!(seen, 7);
        assert_eq!(hops[0].addr.as_deref(), Some("10.0.0.1"));
        assert!(hops[2].addr.is_none() && hops[2].rtt_ms.is_none());
        assert!(hops[6].reached);
    }

    #[test]
    fn trace_stops_after_silent_run_and_trims_tail() {
        let mut n = net();
        n.target_ttl = 40;
        n.silent = (4..40).collect();
        let hops = trace(&mut n, T, |_| {}).unwrap();
        assert_eq!(hops.len(), 3);
        assert!(!hops.iter().any(|h| h.reached));
    }

    #[test]
    fn fully_filtered_path_is_an_error_not_zero_hops() {
        let mut n = net();
        n.target_ttl = 40;
        n.silent = (1..40).collect();
        assert!(trace(&mut n, T, |_| {}).is_err());
    }

    #[test]
    fn mtu_is_1500_on_ethernet_path() {
        assert_eq!(mtu(&mut net(), T).unwrap(), Some(Mtu { bytes: 1500, announced: false }));
    }

    #[test]
    fn mtu_uses_router_announcement() {
        let mut n = net();
        n.path_mtu = 1492;
        assert_eq!(mtu(&mut n, T).unwrap(), Some(Mtu { bytes: 1492, announced: true }));
    }

    #[test]
    fn mtu_found_by_search_on_black_hole_path() {
        let mut n = net();
        n.path_mtu = 1420;
        n.announce = false;
        assert_eq!(mtu(&mut n, T).unwrap(), Some(Mtu { bytes: 1420, announced: false }));
    }

    #[test]
    fn silent_target_is_filtered_not_lossy() {
        let mut n = net();
        n.drop_every = Some(1);
        let e = loss(&mut n, 50, T).unwrap_err();
        assert!(e.to_string().contains("ne répond pas au ping"));
        assert_eq!(n.sent, FILTERED_AFTER, "s'arrête tôt");
    }

    #[test]
    fn loss_counts_missing_replies() {
        let mut n = net();
        n.drop_every = Some(10);
        let l = loss(&mut n, 20, T).unwrap();
        assert_eq!((l.sent, l.received), (20, 18));
        assert!((l.percent - 10.0).abs() < 1e-9);
        assert!(l.rtt.is_some());
    }
}

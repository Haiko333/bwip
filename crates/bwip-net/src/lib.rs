//! Sondes ICMP sans droits administrateur.
//!
//! Un [`Prober`] envoie des échos ICMP vers une adresse IPv4 en réglant le TTL, la taille et le
//! bit « ne pas fragmenter ». À partir de ces sondes, `bwip-core` mesure la perte de paquets,
//! reconstruit le chemin (traceroute) et découvre le MTU.
//!
//! - Linux : socket ICMP « datagramme » (autorisée par `net.ipv4.ping_group_range`) et file
//!   d'erreurs du noyau (`IP_RECVERR`) pour les « TTL dépassé » et « fragmentation nécessaire ».
//! - macOS : socket ICMP « datagramme », réponses lues avec leur en-tête IP.
//! - Windows : `IcmpSendEcho` d'`iphlpapi.dll`, sans privilège.
//!
//! L'API est bloquante : l'appelant la place dans un fil dédié (`spawn_blocking`).

use std::io;
use std::net::Ipv4Addr;
use std::time::Duration;

mod packet;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod sys;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod sys;
#[cfg(windows)]
#[path = "windows.rs"]
mod sys;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
#[path = "unsupported.rs"]
mod sys;

/// Taille minimale d'un paquet : en-tête IPv4 (20) + en-tête ICMP (8).
pub const HEADERS: u16 = 28;

/// Ce que le réseau a répondu à une sonde.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// La cible a répondu à l'écho.
    Echo,
    /// Un routeur intermédiaire a jeté le paquet (TTL arrivé à zéro).
    TtlExceeded(Ipv4Addr),
    /// Paquet trop gros avec « ne pas fragmenter » ; le MTU annoncé quand il est connu.
    FragNeeded { mtu: Option<u16> },
    /// Destination injoignable, signalée par cette adresse.
    Unreachable(Ipv4Addr),
    /// Aucune réponse avant la fin du délai.
    Timeout,
}

/// Réponse à une sonde et temps écoulé depuis l'envoi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reply {
    pub outcome: Outcome,
    pub rtt: Duration,
}

/// Réglages d'une sonde.
#[derive(Debug, Clone, Copy)]
pub struct ProbeOpts {
    pub ttl: u8,
    /// Taille totale du paquet IPv4, en-têtes compris (au moins [`HEADERS`]).
    pub size: u16,
    pub dont_fragment: bool,
    pub timeout: Duration,
}

impl Default for ProbeOpts {
    fn default() -> Self {
        Self { ttl: 64, size: 64, dont_fragment: false, timeout: Duration::from_millis(1000) }
    }
}

/// Sondeur ICMP vers une cible IPv4.
pub struct Prober {
    inner: sys::Prober,
}

impl Prober {
    /// Ouvre le sondeur. Échoue si l'OS refuse l'ICMP sans privilège
    /// (sous Linux : `ping_group_range` qui n'inclut pas le groupe de l'utilisateur).
    pub fn new(target: Ipv4Addr) -> io::Result<Self> {
        Ok(Self { inner: sys::Prober::new(target)? })
    }

    pub fn probe(&mut self, opts: &ProbeOpts) -> io::Result<Reply> {
        if opts.size < HEADERS {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "taille de sonde inférieure aux en-têtes"));
        }
        if opts.ttl == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "TTL nul"));
        }
        self.inner.probe(opts)
    }
}

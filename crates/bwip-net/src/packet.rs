//! Construction et lecture des paquets ICMP (partagé par Linux et macOS).
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::net::Ipv4Addr;

pub const ECHO_REQUEST: u8 = 8;
pub const ECHO_REPLY: u8 = 0;
pub const DEST_UNREACHABLE: u8 = 3;
pub const TIME_EXCEEDED: u8 = 11;
pub const CODE_FRAG_NEEDED: u8 = 4;

/// Somme de contrôle Internet (RFC 1071).
pub fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = data.chunks(2).map(|c| u32::from(u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]))).sum();
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// Écho ICMP : en-tête de 8 octets puis `payload_len` octets de motif.
pub fn echo_request(id: u16, seq: u16, payload_len: usize) -> Vec<u8> {
    let mut pkt = vec![0u8; 8 + payload_len];
    pkt[0] = ECHO_REQUEST;
    pkt[4..6].copy_from_slice(&id.to_be_bytes());
    pkt[6..8].copy_from_slice(&seq.to_be_bytes());
    for (i, b) in pkt[8..].iter_mut().enumerate() {
        *b = (i % 251) as u8;
    }
    let sum = checksum(&pkt);
    pkt[2..4].copy_from_slice(&sum.to_be_bytes());
    pkt
}

/// Numéro de séquence d'un en-tête ICMP d'écho.
pub fn seq_of(icmp: &[u8]) -> Option<u16> {
    icmp.get(6..8).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

/// Identifiant d'un en-tête ICMP d'écho.
pub fn id_of(icmp: &[u8]) -> Option<u16> {
    icmp.get(4..6).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

/// Longueur d'en-tête IPv4 valide (20 à 60 octets).
fn header_len(ip: &[u8]) -> Option<usize> {
    let ihl = usize::from(*ip.first()? & 0x0f) * 4;
    (ihl >= 20).then_some(ihl)
}

/// Ce qu'un paquet ICMP reçu (avec son en-tête IP, comme sous macOS) dit de la sonde `seq`.
#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    EchoReply,
    TimeExceeded(Ipv4Addr),
    FragNeeded(Ipv4Addr, Option<u16>),
    Unreachable(Ipv4Addr),
}

/// Lit un datagramme IPv4 + ICMP et renvoie ce qu'il dit de notre sonde (`id`, `seq` vers
/// `target`), sinon `None`. Un écho ne compte que s'il vient de la cible.
pub fn parse_with_ip_header(buf: &[u8], target: Ipv4Addr, id: u16, seq: u16) -> Option<Parsed> {
    let ihl = header_len(buf)?;
    let from = Ipv4Addr::new(*buf.get(12)?, *buf.get(13)?, *buf.get(14)?, *buf.get(15)?);
    let icmp = buf.get(ihl..)?;
    match *icmp.first()? {
        ECHO_REPLY if from == target && id_of(icmp)? == id && seq_of(icmp)? == seq => Some(Parsed::EchoReply),
        TIME_EXCEEDED | DEST_UNREACHABLE => {
            // L'erreur cite l'en-tête IP d'origine puis les 8 premiers octets de notre écho.
            let quoted = icmp.get(8..)?;
            let qihl = header_len(quoted)?;
            let dest = Ipv4Addr::new(*quoted.get(16)?, *quoted.get(17)?, *quoted.get(18)?, *quoted.get(19)?);
            let orig = quoted.get(qihl..)?;
            if dest != target || *orig.first()? != ECHO_REQUEST || id_of(orig)? != id || seq_of(orig)? != seq {
                return None;
            }
            Some(match (icmp[0], icmp[1]) {
                (TIME_EXCEEDED, _) => Parsed::TimeExceeded(from),
                (_, CODE_FRAG_NEEDED) => {
                    let mtu = u16::from_be_bytes([*icmp.get(6)?, *icmp.get(7)?]);
                    Parsed::FragNeeded(from, (mtu != 0).then_some(mtu))
                }
                _ => Parsed::Unreachable(from),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_of_packet_with_its_checksum_is_zero() {
        let pkt = echo_request(0x1234, 7, 37);
        assert_eq!(checksum(&pkt), 0);
    }

    #[test]
    fn echo_request_carries_id_and_seq() {
        let pkt = echo_request(0xbeef, 513, 0);
        assert_eq!(pkt.len(), 8);
        assert_eq!(pkt[0], ECHO_REQUEST);
        assert_eq!(seq_of(&pkt), Some(513));
        assert_eq!(&pkt[4..6], &[0xbe, 0xef]);
    }

    const TARGET: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);

    fn ip_header(src: [u8; 4], dst: [u8; 4]) -> Vec<u8> {
        let mut h = vec![0u8; 20];
        h[0] = 0x45;
        h[12..16].copy_from_slice(&src);
        h[16..20].copy_from_slice(&dst);
        h
    }

    #[test]
    fn parses_echo_reply_for_matching_seq_only() {
        let mut icmp = echo_request(1, 42, 4);
        icmp[0] = ECHO_REPLY;
        let buf = [ip_header([1, 1, 1, 1], [10, 0, 0, 2]), icmp.clone()].concat();
        assert_eq!(parse_with_ip_header(&buf, TARGET, 1, 42), Some(Parsed::EchoReply));
        assert_eq!(parse_with_ip_header(&buf, TARGET, 1, 43), None);
        assert_eq!(parse_with_ip_header(&buf, TARGET, 2, 42), None, "autre identifiant");
        let spoofed = [ip_header([6, 6, 6, 6], [10, 0, 0, 2]), icmp].concat();
        assert_eq!(parse_with_ip_header(&spoofed, TARGET, 1, 42), None, "écho venu d'ailleurs");
    }

    #[test]
    fn parses_time_exceeded_quoting_our_probe() {
        let quoted = [ip_header([10, 0, 0, 2], [1, 1, 1, 1]), echo_request(1, 9, 0)].concat();
        let mut icmp = vec![TIME_EXCEEDED, 0, 0, 0, 0, 0, 0, 0];
        icmp.extend_from_slice(&quoted);
        let buf = [ip_header([192, 168, 1, 254], [10, 0, 0, 2]), icmp].concat();
        assert_eq!(parse_with_ip_header(&buf, TARGET, 1, 9), Some(Parsed::TimeExceeded(Ipv4Addr::new(192, 168, 1, 254))));
        assert_eq!(parse_with_ip_header(&buf, TARGET, 1, 10), None);
        assert_eq!(parse_with_ip_header(&buf, Ipv4Addr::new(9, 9, 9, 9), 1, 9), None, "sonde vers une autre cible");
    }

    #[test]
    fn parses_frag_needed_with_next_hop_mtu() {
        let quoted = [ip_header([10, 0, 0, 2], [1, 1, 1, 1]), echo_request(1, 3, 0)].concat();
        let mut icmp = vec![DEST_UNREACHABLE, CODE_FRAG_NEEDED, 0, 0, 0, 0, 0x05, 0xd4];
        icmp.extend_from_slice(&quoted);
        let buf = [ip_header([80, 10, 0, 1], [10, 0, 0, 2]), icmp].concat();
        assert_eq!(parse_with_ip_header(&buf, TARGET, 1, 3), Some(Parsed::FragNeeded(Ipv4Addr::new(80, 10, 0, 1), Some(1492))));
    }

    #[test]
    fn truncated_packet_is_ignored() {
        assert_eq!(parse_with_ip_header(&[0x45, 0, 0], TARGET, 1, 1), None);
        // IHL nul : rejeté plutôt que lu comme un en-tête vide
        assert_eq!(parse_with_ip_header(&[0x40; 40], TARGET, 1, 1), None);
    }
}

//! Linux : socket ICMP « datagramme » + file d'erreurs (`IP_RECVERR`).
//!
//! Le noyau réécrit l'identifiant des échos et retire l'en-tête IP des réponses : on reconnaît
//! nos sondes au numéro de séquence. Les erreurs ICMP (TTL dépassé, fragmentation nécessaire)
//! arrivent dans la file d'erreurs de la socket, avec l'adresse du routeur qui les a émises.

use std::io;
use std::mem::{size_of, zeroed};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, SockAddr, Socket, Type};

use crate::packet::{self, CODE_FRAG_NEEDED, DEST_UNREACHABLE, ECHO_REPLY, TIME_EXCEEDED};
use crate::{HEADERS, Outcome, ProbeOpts, Reply};

const SO_EE_ORIGIN_LOCAL: u8 = 1;
const SO_EE_ORIGIN_ICMP: u8 = 2;

pub struct Prober {
    sock: Socket,
    seq: u16,
}

impl Prober {
    pub fn new(target: Ipv4Addr) -> io::Result<Self> {
        let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::ICMPV4))?;
        setsockopt(&sock, libc::IPPROTO_IP, libc::IP_RECVERR, 1)?;
        sock.connect(&SockAddr::from(SocketAddrV4::new(target, 0)))?;
        Ok(Self { sock, seq: 0 })
    }

    pub fn probe(&mut self, opts: &ProbeOpts) -> io::Result<Reply> {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        self.sock.set_ttl_v4(u32::from(opts.ttl))?;
        let pmtu = if opts.dont_fragment { libc::IP_PMTUDISC_PROBE } else { libc::IP_PMTUDISC_DONT };
        setsockopt(&self.sock, libc::IPPROTO_IP, libc::IP_MTU_DISCOVER, pmtu)?;

        let pkt = packet::echo_request(0, seq, usize::from(opts.size - HEADERS));
        let start = Instant::now();
        if let Err(e) = self.sock.send(&pkt) {
            // Plus gros que le MTU de l'interface avec « ne pas fragmenter » : refusé localement.
            if e.raw_os_error() == Some(libc::EMSGSIZE) {
                let mtu = getsockopt(&self.sock, libc::IPPROTO_IP, libc::IP_MTU).ok().and_then(|m| u16::try_from(m).ok());
                return Ok(Reply { outcome: Outcome::FragNeeded { mtu }, rtt: start.elapsed() });
            }
            return Err(e);
        }

        loop {
            let left = opts.timeout.saturating_sub(start.elapsed());
            if left.is_zero() || !self.wait(left)? {
                return Ok(Reply { outcome: Outcome::Timeout, rtt: start.elapsed() });
            }
            if let Some(outcome) = self.read_error_queue(seq)? {
                return Ok(Reply { outcome, rtt: start.elapsed() });
            }
            if let Some(outcome) = self.read_reply(seq)? {
                return Ok(Reply { outcome, rtt: start.elapsed() });
            }
        }
    }

    /// Attend une réponse ou une erreur ; `false` si le délai est écoulé.
    fn wait(&self, left: Duration) -> io::Result<bool> {
        let mut pfd = libc::pollfd { fd: self.sock.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let ms = i32::try_from(left.as_millis().max(1)).unwrap_or(i32::MAX);
        // SAFETY : un seul pollfd valide, sur une socket ouverte.
        let n = unsafe { libc::poll(&mut pfd, 1, ms) };
        match n {
            -1 => {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted { Ok(true) } else { Err(e) }
            }
            0 => Ok(false),
            _ => Ok(true),
        }
    }

    fn read_reply(&self, seq: u16) -> io::Result<Option<Outcome>> {
        let mut buf = [0u8; 2048];
        // SAFETY : tampon valide de la taille annoncée.
        let n = unsafe { libc::recv(self.sock.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) };
        if n < 0 {
            let e = io::Error::last_os_error();
            // Une erreur en attente se lit par la file d'erreurs au tour suivant.
            return match e.kind() {
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(None),
                _ if e.raw_os_error() == Some(libc::EHOSTUNREACH) || e.raw_os_error() == Some(libc::ENETUNREACH) => Ok(None),
                _ => Err(e),
            };
        }
        let icmp = &buf[..n as usize];
        Ok((icmp.first() == Some(&ECHO_REPLY) && packet::seq_of(icmp) == Some(seq)).then_some(Outcome::Echo))
    }

    fn read_error_queue(&self, seq: u16) -> io::Result<Option<Outcome>> {
        let mut data = [0u8; 2048];
        let mut control = [0u8; 512];
        let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
        // SAFETY : msghdr mis à zéro puis rempli avec des tampons qui vivent jusqu'à la fin.
        let mut msg: libc::msghdr = unsafe { zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = control.len() as _; // size_t on glibc, u32 on musl
        // SAFETY : msg pointe vers des tampons valides.
        let n = unsafe { libc::recvmsg(self.sock.as_raw_fd(), &mut msg, libc::MSG_ERRQUEUE | libc::MSG_DONTWAIT) };
        if n < 0 {
            let e = io::Error::last_os_error();
            return if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::Interrupted { Ok(None) } else { Err(e) };
        }
        // Le noyau renvoie le paquet d'origine : notre écho.
        if packet::seq_of(&data[..n as usize]) != Some(seq) {
            return Ok(None);
        }
        // SAFETY : on parcourt les en-têtes de contrôle remplis par le noyau dans `control`.
        unsafe {
            let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
            while !cmsg.is_null() {
                let needed = libc::CMSG_LEN((size_of::<libc::sock_extended_err>() + size_of::<libc::sockaddr_in>()) as u32) as usize;
                if (*cmsg).cmsg_level == libc::IPPROTO_IP && (*cmsg).cmsg_type == libc::IP_RECVERR && (*cmsg).cmsg_len as usize >= needed {
                    let ee = &*(libc::CMSG_DATA(cmsg) as *const libc::sock_extended_err);
                    let offender = ee as *const libc::sock_extended_err as *const u8;
                    let sin = &*(offender.add(size_of::<libc::sock_extended_err>()) as *const libc::sockaddr_in);
                    let from = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                    return Ok(Some(classify(ee.ee_origin, ee.ee_type, ee.ee_code, ee.ee_info, from)));
                }
                cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
            }
        }
        Ok(None)
    }
}

fn classify(origin: u8, kind: u8, code: u8, info: u32, from: Ipv4Addr) -> Outcome {
    match (origin, kind, code) {
        (SO_EE_ORIGIN_LOCAL, _, _) => Outcome::FragNeeded { mtu: u16::try_from(info).ok().filter(|m| *m > 0) },
        (SO_EE_ORIGIN_ICMP, TIME_EXCEEDED, _) => Outcome::TtlExceeded(from),
        (SO_EE_ORIGIN_ICMP, DEST_UNREACHABLE, CODE_FRAG_NEEDED) => Outcome::FragNeeded { mtu: u16::try_from(info).ok().filter(|m| *m > 0) },
        _ => Outcome::Unreachable(from),
    }
}

fn setsockopt(sock: &Socket, level: i32, name: i32, value: i32) -> io::Result<()> {
    // SAFETY : option entière passée par pointeur avec sa taille exacte.
    let r = unsafe { libc::setsockopt(sock.as_raw_fd(), level, name, (&value as *const i32).cast(), size_of::<i32>() as libc::socklen_t) };
    if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

fn getsockopt(sock: &Socket, level: i32, name: i32) -> io::Result<i32> {
    let mut value: i32 = 0;
    let mut len = size_of::<i32>() as libc::socklen_t;
    // SAFETY : tampon entier et longueur valides.
    let r = unsafe { libc::getsockopt(sock.as_raw_fd(), level, name, (&mut value as *mut i32).cast(), &mut len) };
    if r == 0 { Ok(value) } else { Err(io::Error::last_os_error()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_kernel_errors() {
        let from = Ipv4Addr::new(10, 0, 0, 1);
        assert_eq!(classify(SO_EE_ORIGIN_ICMP, TIME_EXCEEDED, 0, 0, from), Outcome::TtlExceeded(from));
        assert_eq!(classify(SO_EE_ORIGIN_ICMP, DEST_UNREACHABLE, CODE_FRAG_NEEDED, 1492, from), Outcome::FragNeeded { mtu: Some(1492) });
        assert_eq!(classify(SO_EE_ORIGIN_ICMP, DEST_UNREACHABLE, 1, 0, from), Outcome::Unreachable(from));
        assert_eq!(classify(SO_EE_ORIGIN_LOCAL, 0, 0, 1500, from), Outcome::FragNeeded { mtu: Some(1500) });
    }
}

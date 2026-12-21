//! macOS : socket ICMP « datagramme » (autorisée sans privilège).
//!
//! Les réponses arrivent avec leur en-tête IP. Les erreurs ICMP qui citent notre écho
//! (TTL dépassé, injoignable, fragmentation nécessaire) arrivent sur la même socket.
//! Vérifié sur macOS par `tests/loopback.rs` (CI) ; le traceroute réel reste à essayer.

use std::io;
use std::mem::size_of;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, SockAddr, Socket, Type};

use crate::packet::{self, Parsed};
use crate::{HEADERS, Outcome, ProbeOpts, Reply};

/// `IP_DONTFRAG` de `<netinet/in.h>` sous Darwin.
const IP_DONTFRAG: i32 = 28;

pub struct Prober {
    sock: Socket,
    target: SockAddr,
    target_ip: Ipv4Addr,
    id: u16,
    seq: u16,
}

impl Prober {
    pub fn new(target: Ipv4Addr) -> io::Result<Self> {
        let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::ICMPV4))?;
        Ok(Self { sock, target: SockAddr::from(SocketAddrV4::new(target, 0)), target_ip: target, id: std::process::id() as u16, seq: 0 })
    }

    pub fn probe(&mut self, opts: &ProbeOpts) -> io::Result<Reply> {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        self.sock.set_ttl_v4(u32::from(opts.ttl))?;
        setsockopt(&self.sock, libc::IPPROTO_IP, IP_DONTFRAG, i32::from(opts.dont_fragment))?;

        let pkt = packet::echo_request(self.id, seq, usize::from(opts.size - HEADERS));
        let start = Instant::now();
        if let Err(e) = self.sock.send_to(&pkt, &self.target) {
            if e.raw_os_error() == Some(libc::EMSGSIZE) {
                return Ok(Reply { outcome: Outcome::FragNeeded { mtu: None }, rtt: start.elapsed() });
            }
            return Err(e);
        }

        let mut buf = [0u8; 2048];
        loop {
            let left = opts.timeout.saturating_sub(start.elapsed());
            if left.is_zero() || !wait(&self.sock, left)? {
                return Ok(Reply { outcome: Outcome::Timeout, rtt: start.elapsed() });
            }
            // SAFETY : tampon valide de la taille annoncée.
            let n = unsafe { libc::recv(self.sock.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), libc::MSG_DONTWAIT) };
            if n < 0 {
                let e = io::Error::last_os_error();
                if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) {
                    continue;
                }
                return Err(e);
            }
            let outcome = match packet::parse_with_ip_header(&buf[..n as usize], self.target_ip, self.id, seq) {
                Some(Parsed::EchoReply) => Outcome::Echo,
                Some(Parsed::TimeExceeded(from)) => Outcome::TtlExceeded(from),
                Some(Parsed::FragNeeded(_, mtu)) => Outcome::FragNeeded { mtu },
                Some(Parsed::Unreachable(from)) => Outcome::Unreachable(from),
                None => continue,
            };
            return Ok(Reply { outcome, rtt: start.elapsed() });
        }
    }
}

fn wait(sock: &Socket, left: Duration) -> io::Result<bool> {
    let mut pfd = libc::pollfd { fd: sock.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    let ms = i32::try_from(left.as_millis().max(1)).unwrap_or(i32::MAX);
    // SAFETY : un seul pollfd valide, sur une socket ouverte.
    match unsafe { libc::poll(&mut pfd, 1, ms) } {
        -1 => {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted { Ok(true) } else { Err(e) }
        }
        0 => Ok(false),
        _ => Ok(true),
    }
}

fn setsockopt(sock: &Socket, level: i32, name: i32, value: i32) -> io::Result<()> {
    // SAFETY : option entière passée par pointeur avec sa taille exacte.
    let r = unsafe { libc::setsockopt(sock.as_raw_fd(), level, name, (&value as *const i32).cast(), size_of::<i32>() as libc::socklen_t) };
    if r == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

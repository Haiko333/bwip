//! Windows : `IcmpSendEcho` d'`iphlpapi.dll`, utilisable sans privilège.
//!
//! L'API gère elle-même l'identifiant, la séquence et la lecture des erreurs ICMP : on lui donne
//! le TTL, la taille et le drapeau « ne pas fragmenter », elle renvoie un statut.
//! Vérifié sur Windows par `tests/loopback.rs` (CI) ; le traceroute réel reste à essayer.

use std::ffi::c_void;
use std::io;
use std::net::Ipv4Addr;
use std::time::Instant;

use crate::{HEADERS, Outcome, ProbeOpts, Reply};

type Handle = *mut c_void;
const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

const IP_SUCCESS: u32 = 0;
const IP_STATUS_BASE: u32 = 11000;
const IP_DEST_NET_UNREACHABLE: u32 = 11002;
const IP_DEST_HOST_UNREACHABLE: u32 = 11003;
const IP_DEST_PROT_UNREACHABLE: u32 = 11004;
const IP_DEST_PORT_UNREACHABLE: u32 = 11005;
const IP_PACKET_TOO_BIG: u32 = 11009;
const IP_REQ_TIMED_OUT: u32 = 11010;
const IP_TTL_EXPIRED_TRANSIT: u32 = 11013;
const IP_FLAG_DF: u8 = 0x2;

#[repr(C)]
struct IpOptionInformation {
    ttl: u8,
    tos: u8,
    flags: u8,
    options_size: u8,
    options_data: *mut u8,
}

#[repr(C)]
struct IcmpEchoReply {
    address: u32,
    status: u32,
    round_trip_time: u32,
    data_size: u16,
    reserved: u16,
    data: *mut c_void,
    options: IpOptionInformation,
}

#[link(name = "iphlpapi")]
unsafe extern "system" {
    fn IcmpCreateFile() -> Handle;
    fn IcmpCloseHandle(handle: Handle) -> i32;
    fn IcmpSendEcho(
        handle: Handle,
        destination: u32,
        request_data: *const c_void,
        request_size: u16,
        request_options: *const IpOptionInformation,
        reply_buffer: *mut c_void,
        reply_size: u32,
        timeout: u32,
    ) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;
}

pub struct Prober {
    handle: Handle,
    target: Ipv4Addr,
}

// SAFETY : le handle ICMP n'est utilisé que par le propriétaire du Prober (&mut self).
unsafe impl Send for Prober {}

impl Prober {
    pub fn new(target: Ipv4Addr) -> io::Result<Self> {
        // SAFETY : appel sans argument ; on vérifie le handle renvoyé.
        let handle = unsafe { IcmpCreateFile() };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { handle, target })
    }

    pub fn probe(&mut self, opts: &ProbeOpts) -> io::Result<Reply> {
        let payload = vec![0x42u8; usize::from(opts.size - HEADERS)];
        let options = IpOptionInformation {
            ttl: opts.ttl,
            tos: 0,
            flags: if opts.dont_fragment { IP_FLAG_DF } else { 0 },
            options_size: 0,
            options_data: std::ptr::null_mut(),
        };
        // Réponse + données renvoyées + marge pour un message d'erreur ICMP (doc Microsoft).
        let mut reply = vec![0u8; std::mem::size_of::<IcmpEchoReply>() + payload.len() + 8 + 64];
        let timeout = u32::try_from(opts.timeout.as_millis()).unwrap_or(u32::MAX);
        let start = Instant::now();
        // SAFETY : tampons valides de la taille annoncée ; adresse en ordre réseau.
        let n = unsafe {
            IcmpSendEcho(
                self.handle,
                u32::from_ne_bytes(self.target.octets()),
                payload.as_ptr().cast(),
                payload.len() as u16,
                &options,
                reply.as_mut_ptr().cast(),
                reply.len() as u32,
                timeout,
            )
        };
        let rtt = start.elapsed();
        // Même en échec (TTL dépassé…), l'API remplit la réponse : l'adresse du routeur y est.
        // SAFETY : le tampon, mis à zéro, est au moins de la taille d'une ICMP_ECHO_REPLY.
        let r = unsafe { std::ptr::read_unaligned(reply.as_ptr().cast::<IcmpEchoReply>()) };
        // SAFETY : lecture de l'erreur du fil courant.
        let status = if n == 0 { unsafe { GetLastError() } } else { r.status };
        let from = Ipv4Addr::from(r.address.to_ne_bytes());
        let outcome = match status {
            IP_SUCCESS => Outcome::Echo,
            IP_TTL_EXPIRED_TRANSIT => Outcome::TtlExceeded(from),
            IP_PACKET_TOO_BIG => Outcome::FragNeeded { mtu: None },
            IP_REQ_TIMED_OUT => Outcome::Timeout,
            IP_DEST_NET_UNREACHABLE | IP_DEST_HOST_UNREACHABLE | IP_DEST_PROT_UNREACHABLE | IP_DEST_PORT_UNREACHABLE => {
                Outcome::Unreachable(from)
            }
            // En dessous de IP_STATUS_BASE : vraie erreur système, pas une réponse du réseau.
            other if other < IP_STATUS_BASE => return Err(io::Error::from_raw_os_error(other as i32)),
            _ => Outcome::Timeout,
        };
        Ok(Reply { outcome, rtt })
    }
}

impl Drop for Prober {
    fn drop(&mut self) {
        // SAFETY : handle ouvert par IcmpCreateFile, fermé une seule fois.
        unsafe { IcmpCloseHandle(self.handle) };
    }
}

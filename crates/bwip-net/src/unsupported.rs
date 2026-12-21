//! Autres OS : pas de sonde ICMP, bwip affiche « non disponible ».

use std::io;
use std::net::Ipv4Addr;

use crate::{ProbeOpts, Reply};

pub struct Prober;

impl Prober {
    pub fn new(_target: Ipv4Addr) -> io::Result<Self> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "sondes ICMP non prises en charge sur cet OS"))
    }

    pub fn probe(&mut self, _opts: &ProbeOpts) -> io::Result<Reply> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "sondes ICMP non prises en charge sur cet OS"))
    }
}

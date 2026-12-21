//! Sondes réelles vers 127.0.0.1 : exerce le code propre à l'OS (CI Linux, macOS, Windows).
use std::net::Ipv4Addr;

use bwip_net::{Outcome, ProbeOpts, Prober};

#[test]
fn loopback_answers_echo_and_large_dont_fragment_probe() {
    let mut p = Prober::new(Ipv4Addr::LOCALHOST).expect("ICMP sans privilège refusé");
    assert_eq!(p.probe(&ProbeOpts::default()).unwrap().outcome, Outcome::Echo);
    let big = ProbeOpts { size: 1500, dont_fragment: true, ..Default::default() };
    assert_eq!(p.probe(&big).unwrap().outcome, Outcome::Echo);
    // Plusieurs sondes de suite sur la même socket : les numéros de séquence ne se mélangent pas.
    for _ in 0..3 {
        assert_eq!(p.probe(&ProbeOpts::default()).unwrap().outcome, Outcome::Echo);
    }
}

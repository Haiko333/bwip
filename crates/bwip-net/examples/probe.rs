//! Essai en direct : `cargo run -p bwip-net --example probe -- 1.1.1.1`
use bwip_net::{Outcome, ProbeOpts, Prober};
use std::time::Duration;

fn main() -> std::io::Result<()> {
    let target = std::env::args().nth(1).unwrap_or_else(|| "1.1.1.1".into()).parse().expect("adresse IPv4");
    let mut p = Prober::new(target)?;
    let echo = p.probe(&ProbeOpts::default())?;
    println!("écho : {:?}", echo);
    for ttl in 1..=12 {
        let r = p.probe(&ProbeOpts { ttl, timeout: Duration::from_millis(800), ..Default::default() })?;
        println!("ttl {ttl:2} : {:?} en {:.1} ms", r.outcome, r.rtt.as_secs_f64() * 1e3);
        if r.outcome == Outcome::Echo {
            break;
        }
    }
    for size in [1500u16, 1501, 1472, 9000] {
        let r = p.probe(&ProbeOpts { size, dont_fragment: true, ..Default::default() })?;
        println!("taille {size} DF : {:?}", r.outcome);
    }
    Ok(())
}

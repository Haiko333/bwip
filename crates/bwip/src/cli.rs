//! Mode sans interface : texte lisible, JSON ou CSV.

use std::io::Write;

use bwip_core::{Event, Report};

use crate::format::{fr, ms, private, rate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Text,
    Json,
    Csv,
}

/// Progression en texte (sur stderr, pour ne pas polluer une sortie redirigée).
pub fn progress(e: &Event) {
    let mut err = std::io::stderr();
    let _ = match e {
        Event::Phase { phase } => writeln!(err, "· {}…", phase.label()),
        Event::Skipped { skipped } => writeln!(err, "  {} : non mesuré ({})", skipped.phase.label(), skipped.reason),
        _ => Ok(()),
    };
}

pub fn print(r: &Report, out: Output, privacy: bool) -> std::io::Result<()> {
    let mut o = std::io::stdout().lock();
    match out {
        Output::Json => {
            let r = if privacy { r.redacted() } else { r.clone() };
            writeln!(o, "{}", serde_json::to_string_pretty(&r).map_err(std::io::Error::other)?)
        }
        Output::Csv => {
            writeln!(o, "{}", CSV_HEADER)?;
            writeln!(o, "{}", csv_row(&if privacy { r.redacted() } else { r.clone() }))
        }
        Output::Text => text(&mut o, r, privacy),
    }
}

pub const CSV_HEADER: &str = "started_at,server,down_mbps,up_mbps,idle_ms,loaded_ms,grade,jitter_ms,loss_pct,dns_ms,mtu,hops";

pub fn csv_row(r: &Report) -> String {
    let opt = |v: Option<f64>| v.map(|x| format!("{x:.2}")).unwrap_or_default();
    let loaded = [r.latency.loaded_down, r.latency.loaded_up].into_iter().flatten().map(|s| s.median).reduce(f64::max);
    format!(
        "{},{},{},{},{},{},{},{},{},{},{},{}",
        r.started_at,
        r.server.replace(',', " "),
        opt(r.download.as_ref().map(|d| d.mbps)),
        opt(r.upload.as_ref().map(|u| u.mbps)),
        opt(r.latency.idle.map(|s| s.median)),
        opt(loaded),
        r.latency.grade.map(|g| g.as_str()).unwrap_or_default(),
        opt(r.latency.idle.map(|s| s.jitter)),
        opt(r.loss.as_ref().map(|l| l.percent)),
        opt(r.dns.as_ref().map(|d| d.cold_ms)),
        r.mtu.as_ref().map(|m| m.bytes.to_string()).unwrap_or_default(),
        r.trace.len(),
    )
}

fn text(o: &mut impl Write, r: &Report, privacy: bool) -> std::io::Result<()> {
    let c = &r.connection;
    let dash = || "—".to_string();
    writeln!(o)?;
    writeln!(o, "  {}", r.verdict.title)?;
    writeln!(o, "  {}", r.verdict.detail)?;
    writeln!(o)?;
    writeln!(o, "  ↓ téléchargement  {} Mbit/s", r.download.as_ref().map(|d| rate(d.mbps)).unwrap_or_else(dash))?;
    writeln!(o, "  ↑ envoi           {} Mbit/s", r.upload.as_ref().map(|u| rate(u.mbps)).unwrap_or_else(dash))?;
    let lat = &r.latency;
    writeln!(
        o,
        "  latence           repos {} ms · sous charge {} ms · gigue {} ms · bufferbloat {}",
        lat.idle.map(|s| ms(s.median)).unwrap_or_else(dash),
        [lat.loaded_down, lat.loaded_up].into_iter().flatten().map(|s| s.median).reduce(f64::max).map(ms).unwrap_or_else(dash),
        lat.idle.map(|s| fr(s.jitter, 1)).unwrap_or_else(dash),
        lat.grade.map(|g| g.as_str().to_string()).unwrap_or_else(dash),
    )?;
    writeln!(
        o,
        "  perte             {}",
        r.loss.as_ref().map(|l| format!("{} % sur {} paquets", fr(l.percent, 1), l.sent)).unwrap_or_else(dash)
    )?;
    writeln!(o, "  dns               {}", r.dns.as_ref().map(|d| format!("{} ms", ms(d.cold_ms))).unwrap_or_else(dash))?;
    writeln!(o, "  mtu               {}", r.mtu.as_ref().map(|m| format!("{} octets", m.bytes)).unwrap_or_else(dash))?;
    writeln!(o, "  chemin            {}", if r.trace.is_empty() { "—".into() } else { crate::format::hops(r.trace.len()) })?;
    writeln!(o)?;
    writeln!(o, "  {} · {} · {}", r.server, private(c.isp.as_deref(), privacy), private(c.interface.as_deref(), privacy))?;
    for s in &r.skipped {
        writeln!(o, "  {} non mesuré : {}", s.phase.label(), s.reason)?;
    }
    Ok(())
}

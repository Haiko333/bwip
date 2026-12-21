//! Déroule un test complet et publie chaque mesure sous forme d'[`Event`].

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::Client;
use tokio::sync::mpsc::UnboundedSender;

use crate::cloudflare::{self, HOST};
use crate::diag;
use crate::local;
use crate::model::*;
use crate::stats::{grade, stats};
use crate::throughput::{self, Load};
use crate::verdict::verdict;

const IDLE_PROBES: usize = 20;
const IDLE_GAP: Duration = Duration::from_millis(50);
const LOADED_GAP: Duration = Duration::from_millis(100);
/// En dessous, la latence sous charge n'est pas notée.
const MIN_LOADED: usize = 3;
const ICMP_TIMEOUT: Duration = Duration::from_millis(1000);
const TRACE_TIMEOUT: Duration = Duration::from_millis(800);

#[derive(Debug, Clone)]
pub struct Options {
    pub base: String,
    /// Durée maximale de chaque sens.
    pub seconds: f64,
    /// Plafond d'octets par sens.
    pub max_bytes: u64,
    pub streams_down: usize,
    pub streams_up: usize,
    /// Perte, traceroute et MTU (sondes ICMP).
    pub diagnostics: bool,
    /// Force l'IPv4 pour les mesures HTTP.
    pub ipv4: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            base: cloudflare::DEFAULT_BASE.into(),
            seconds: 8.0,
            max_bytes: 50_000_000,
            streams_down: 6,
            streams_up: 4,
            diagnostics: true,
            ipv4: false,
        }
    }
}

/// Envoi des événements, avec l'horloge du test et la chronologie de latence.
#[derive(Clone)]
struct Feed {
    tx: UnboundedSender<Event>,
    start: Instant,
    timeline: Arc<Mutex<Vec<(f64, f64, Phase)>>>,
}

impl Feed {
    fn send(&self, e: Event) {
        // Le récepteur peut être parti : le test est alors abandonné par son propriétaire
        // (tâche annulée), et les sondes ICMP s'arrêtent d'elles-mêmes (`cancelled`).
        let _ = self.tx.send(e);
    }
    fn t(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
    fn phase(&self, phase: Phase) {
        self.send(Event::Phase { phase });
    }
    fn latency(&self, ms: f64, phase: Phase) {
        let t = self.t();
        if let Ok(mut tl) = self.timeline.lock() {
            tl.push((t, ms, phase));
        }
        self.send(Event::Latency { t, ms, phase });
    }
    /// Plus personne n'écoute : le test a été abandonné.
    fn cancelled(&self) -> bool {
        self.tx.is_closed()
    }
    fn skip(&self, skipped: &mut Vec<Skipped>, phase: Phase, reason: String) {
        let s = Skipped { phase, reason };
        self.send(Event::Skipped { skipped: s.clone() });
        skipped.push(s);
    }
}

/// Lance le test. Chaque mesure part dans `tx` ; renvoie le rapport (aussi envoyé en `Done`).
pub async fn run(opts: Options, tx: UnboundedSender<Event>) -> Result<Report, String> {
    let feed = Feed { tx, start: Instant::now(), timeline: Arc::new(Mutex::new(Vec::new())) };
    let result = run_inner(&opts, &feed).await;
    match &result {
        Ok(report) => feed.send(Event::Done { report: Box::new(report.clone()) }),
        Err(message) => feed.send(Event::Failed { message: message.clone() }),
    }
    result
}

async fn run_inner(opts: &Options, feed: &Feed) -> Result<Report, String> {
    let started_at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let client = cloudflare::client(opts.ipv4).map_err(|e| format!("client HTTP impossible : {e}"))?;
    let probe_client = cloudflare::client(opts.ipv4).map_err(|e| format!("client HTTP impossible : {e}"))?;
    let base = opts.base.trim_end_matches('/');
    let host = reqwest::Url::parse(base).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| HOST.into());
    let mut skipped = Vec::new();

    feed.phase(Phase::Meta);
    let mut connection = cloudflare::connection(&client, base)
        .await
        .map_err(|e| format!("{host} ne répond pas ({e}). Vérifie la connexion ou essaie un autre serveur."))?;
    let server_v4 = local::ipv4_of(&host).await;
    connection.server_ip = server_v4.map(|ip| ip.to_string());
    if let Some((iface, local_ip)) = server_v4.map(IpAddr::V4).and_then(local::route_to) {
        connection.vpn |= local::looks_like_vpn(&iface);
        connection.interface = Some(iface);
        connection.local_ip = Some(local_ip.to_string());
    }
    feed.send(Event::Connection { connection: connection.clone() });

    feed.phase(Phase::Dns);
    let dns = local::dns(&host).await;
    feed.send(Event::Dns { dns: dns.clone() });

    feed.phase(Phase::Idle);
    let mut idle = Vec::new();
    for _ in 0..IDLE_PROBES {
        if let Ok(ms) = cloudflare::latency_ms(&probe_client, base).await {
            idle.push(ms);
            feed.latency(ms, Phase::Idle);
        }
        tokio::time::sleep(IDLE_GAP).await;
    }

    let mut notes = Vec::new();
    let (download, loaded_down) = direction(opts, feed, (&client, &probe_client), base, Direction::Down, &mut skipped, &mut notes).await;
    let (upload, loaded_up) = direction(opts, feed, (&client, &probe_client), base, Direction::Up, &mut skipped, &mut notes).await;

    let idle_stats = stats(&idle);
    let increase = idle_stats
        .and_then(|i| [loaded_down, loaded_up].into_iter().flatten().map(|l| l.median - i.median).reduce(f64::max).map(|d| d.max(0.0)));

    let (loss, trace, mtu) = if opts.diagnostics {
        diagnostics(feed, server_v4, &mut skipped).await
    } else {
        for p in [Phase::Loss, Phase::Trace, Phase::Mtu] {
            feed.skip(&mut skipped, p, "désactivé (--no-diag)".into());
        }
        (None, Vec::new(), None)
    };

    let timeline = feed.timeline.lock().map(|t| t.clone()).unwrap_or_default();
    let mut report = Report {
        started_at,
        seconds: feed.t(),
        server: format!("Cloudflare {}", connection.colo.as_deref().unwrap_or(&host)),
        connection,
        download,
        upload,
        latency: Latency {
            idle: idle_stats,
            loaded_down,
            loaded_up,
            increase,
            grade: increase.map(grade),
            note: if increase.is_none() { notes.into_iter().next() } else { None },
            timeline,
        },
        dns: Some(dns),
        loss,
        trace,
        mtu,
        skipped,
        verdict: Verdict { level: Level::Good, title: String::new(), detail: String::new() },
    };
    report.verdict = verdict(&report);
    Ok(report)
}

/// Un sens de débit, avec des sondes de latence en parallèle (latence sous charge).
async fn direction(
    opts: &Options,
    feed: &Feed,
    // (client de charge, client des sondes de latence)
    (client, probe_client): (&Client, &Client),
    base: &str,
    dir: Direction,
    skipped: &mut Vec<Skipped>,
    notes: &mut Vec<String>,
) -> (Option<Throughput>, Option<Stats>) {
    let phase = if dir == Direction::Down { Phase::Download } else { Phase::Upload };
    feed.phase(phase);
    let loaded = Arc::new(Mutex::new(Vec::new()));
    // Gardée : si le test est abandonné pendant la mesure, la boucle de sondes s'arrête aussi.
    let _prober = {
        let (feed, probe_client, base, loaded) = (feed.clone(), probe_client.clone(), base.to_string(), loaded.clone());
        AbortOnDrop(tokio::spawn(async move {
            loop {
                if let Ok(ms) = cloudflare::latency_ms(&probe_client, &base).await {
                    feed.latency(ms, phase);
                    if let Ok(mut l) = loaded.lock() {
                        l.push(ms);
                    }
                }
                tokio::time::sleep(LOADED_GAP).await;
            }
        }))
    };
    let load = Load {
        direction: dir,
        streams: if dir == Direction::Down { opts.streams_down } else { opts.streams_up },
        max: Duration::from_secs_f64(opts.seconds),
        max_bytes: opts.max_bytes,
    };
    let result = throughput::measure(client, base, load, |_, mbps| {
        feed.send(Event::Throughput { direction: dir, t: feed.t(), mbps });
    })
    .await;
    drop(_prober);
    let samples = loaded.lock().map(|l| l.clone()).unwrap_or_default();
    let loaded = if samples.len() >= MIN_LOADED {
        stats(&samples)
    } else {
        if result.is_ok() {
            notes.push("charge trop courte pour noter la latence sous charge : augmente --max-mb".into());
        }
        None
    };
    match result {
        Ok(t) => (Some(t), loaded),
        Err(reason) => {
            feed.skip(skipped, phase, reason);
            (None, loaded)
        }
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Sondeur qui s'interrompt dès que le test est abandonné.
struct Cancellable<P> {
    inner: P,
    feed: Feed,
}

impl<P: diag::Probe> diag::Probe for Cancellable<P> {
    fn probe(&mut self, opts: &bwip_net::ProbeOpts) -> std::io::Result<bwip_net::Reply> {
        if self.feed.cancelled() {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "test interrompu"));
        }
        self.inner.probe(opts)
    }
}

/// Perte, chemin et MTU par sondes ICMP, dans un fil dédié (API bloquante).
async fn diagnostics(feed: &Feed, server: Option<std::net::Ipv4Addr>, skipped: &mut Vec<Skipped>) -> (Option<Loss>, Vec<Hop>, Option<Mtu>) {
    let Some(target) = server else {
        for p in [Phase::Loss, Phase::Trace, Phase::Mtu] {
            feed.skip(skipped, p, "pas d'adresse IPv4 pour le serveur".into());
        }
        return (None, Vec::new(), None);
    };
    let feed2 = feed.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let mut prober = Cancellable { inner: diag::open(target)?, feed: feed2.clone() };
        let mut notes = Vec::new();
        feed2.phase(Phase::Loss);
        let loss = diag::loss(&mut prober, diag::LOSS_PROBES, ICMP_TIMEOUT).map_err(|e| notes.push((Phase::Loss, e.to_string()))).ok();
        let echo_ok = loss.is_some();
        if let Some(l) = &loss {
            feed2.send(Event::Loss { loss: l.clone() });
        }
        feed2.phase(Phase::Trace);
        let trace = diag::trace(&mut prober, TRACE_TIMEOUT, |hop| feed2.send(Event::Hop { hop: hop.clone() }))
            .map_err(|e| notes.push((Phase::Trace, e.to_string())))
            .unwrap_or_default();
        feed2.phase(Phase::Mtu);
        // La recherche du MTU repose sur l'écho : inutile si la cible ne répond pas au ping.
        let mtu = match echo_ok.then(|| diag::mtu(&mut prober, ICMP_TIMEOUT)) {
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                notes.push((Phase::Mtu, e.to_string()));
                None
            }
            None => {
                notes.push((Phase::Mtu, "la cible ne répond pas au ping".into()));
                None
            }
        };
        if let Some(m) = &mtu {
            feed2.send(Event::Mtu { mtu: m.clone() });
        }
        Ok::<_, String>((loss, trace, mtu, notes))
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);

    match outcome {
        Ok((loss, trace, mtu, notes)) => {
            for (phase, reason) in notes {
                feed.skip(skipped, phase, reason);
            }
            (loss, trace, mtu)
        }
        Err(reason) => {
            for p in [Phase::Loss, Phase::Trace, Phase::Mtu] {
                feed.skip(skipped, p, reason.clone());
            }
            (None, Vec::new(), None)
        }
    }
}

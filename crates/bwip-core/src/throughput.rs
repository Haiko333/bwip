//! Débit en téléchargement et en envoi, avec plusieurs flux en parallèle.
//!
//! - Téléchargement : on compte les octets reçus, au fil de l'eau.
//! - Envoi : on ne compte que les requêtes confirmées par le serveur. Les octets confiés à la
//!   socket partent d'abord dans les tampons du système et gonfleraient le débit.
//! - Cloudflare limite le volume par adresse IP : 429 en téléchargement (on dit combien de temps
//!   attendre), requêtes figées puis 502 en envoi (on s'arrête dès que plus rien n'avance).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::StreamExt;
use reqwest::{Body, Client, Response, StatusCode};
use tokio::task::JoinSet;

use crate::model::{Direction, Throughput};
use crate::stats::{mbps, peak_mbps, steady_mbps};

pub const SAMPLE: Duration = Duration::from_millis(100);
const PEAK_WINDOW: usize = 5;
const DOWN_CHUNK: u64 = 10_000_000;
/// 1 Mo : la première confirmation arrive vite même sur une ligne lente (ADSL, 4G).
const UP_CHUNK: usize = 1_000_000;
/// Plus rien de reçu ou de confirmé depuis ce délai (après un premier progrès) : la mesure s'arrête.
const STALL: Duration = Duration::from_secs(3);
/// Envoi : le direct est lissé sur 1 s, les confirmations arrivant par paquets de 2 Mo.
const UP_SMOOTH: usize = 10;
const RETRIES: u32 = 3;
const RETRY_GAP: Duration = Duration::from_millis(250);
/// En dessous, une mesure interrompue n'est pas assez longue pour être fiable.
const MIN_PARTIAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy)]
pub struct Load {
    pub direction: Direction,
    pub streams: usize,
    pub max: Duration,
    /// Plafond d'octets : Cloudflare limite le volume par adresse IP.
    pub max_bytes: u64,
}

/// État partagé par les flux d'une mesure.
struct Shared {
    /// Octets reçus (téléchargement) ou confirmés par le serveur (envoi).
    done: AtomicU64,
    stop: AtomicBool,
    /// Erreur qui arrête toute la mesure (limite de Cloudflare).
    fatal: Mutex<Option<String>>,
    /// Dernière erreur d'un flux terminé, pour expliquer un échec complet.
    last_error: Mutex<Option<String>>,
    finished: AtomicU64,
    start: Instant,
}

/// Arme l'arrêt si la mesure est abandonnée en cours de route.
struct StopOnDrop(Arc<Shared>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

impl Shared {
    fn halt(&self, reason: String) {
        if let Ok(mut f) = self.fatal.lock() {
            f.get_or_insert(reason);
        }
        self.stop.store(true, Ordering::Relaxed);
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Mesure un sens. `on_sample(t, mbps)` reçoit le débit de chaque tranche de 100 ms.
pub async fn measure(client: &Client, base: &str, load: Load, mut on_sample: impl FnMut(f64, f64)) -> Result<Throughput, String> {
    let shared = Arc::new(Shared {
        done: AtomicU64::new(0),
        stop: AtomicBool::new(false),
        fatal: Mutex::new(None),
        last_error: Mutex::new(None),
        finished: AtomicU64::new(0),
        start: Instant::now(),
    });
    // JoinSet : si la mesure est abandonnée (page fermée, touche R), ses flux meurent avec elle.
    let mut workers = JoinSet::new();
    for _ in 0..load.streams {
        let (client, base, shared) = (client.clone(), base.to_string(), shared.clone());
        workers.spawn(async move {
            let result = match load.direction {
                Direction::Down => download(&client, &base, &shared).await,
                Direction::Up => upload(&client, &base, &shared, load.max + RETRY_GAP * 8).await,
            };
            if let (Err(e), Ok(mut last)) = (&result, shared.last_error.lock()) {
                *last = Some(e.clone());
            }
            shared.finished.fetch_add(1, Ordering::Relaxed);
            result
        });
    }
    let _stop_on_drop = StopOnDrop(shared.clone());

    let mut cumulative: Vec<u64> = Vec::new();
    let mut tick = tokio::time::interval(SAMPLE);
    tick.tick().await;
    let smooth = if load.direction == Direction::Up { UP_SMOOTH } else { 1 };
    let mut last_progress = Instant::now();
    loop {
        tick.tick().await;
        let total = shared.done.load(Ordering::Relaxed);
        if cumulative.last().is_none_or(|&prev| total > prev) {
            last_progress = Instant::now();
        }
        cumulative.push(total);
        let back = cumulative.len().saturating_sub(smooth + 1);
        let from = if cumulative.len() > smooth { cumulative[back] } else { 0 };
        let window = cumulative.len().min(smooth) as f64 * SAMPLE.as_secs_f64();
        on_sample(shared.start.elapsed().as_secs_f64(), mbps(total - from, window));
        let all_done = shared.finished.load(Ordering::Relaxed) as usize >= load.streams;
        // Avant la première confirmation (ligne lente), seule la durée maximale arrête la mesure.
        let stalled = total > 0 && last_progress.elapsed() >= STALL;
        if shared.start.elapsed() >= load.max || total >= load.max_bytes || shared.stopped() || all_done || stalled {
            break;
        }
    }
    // Les tranches figées en fin de mesure ne disent rien du débit.
    while cumulative.len() > 1 && cumulative[cumulative.len() - 1] == cumulative[cumulative.len() - 2] {
        cumulative.pop();
    }
    shared.stop.store(true, Ordering::Relaxed);
    let seconds = shared.start.elapsed().as_secs_f64();
    let mut last_error = shared.last_error.lock().ok().and_then(|e| e.clone());
    workers.abort_all();
    while let Some(r) = workers.join_next().await {
        if let Ok(Err(e)) = r {
            last_error = Some(e);
        }
    }

    let fatal = shared.fatal.lock().ok().and_then(|f| f.clone());
    let bytes = *cumulative.last().unwrap_or(&0);
    let enough = Duration::from_secs_f64(seconds) >= MIN_PARTIAL;
    if bytes == 0 || (fatal.is_some() && !enough) {
        return Err(fatal.or(last_error).unwrap_or_else(|| "aucun octet transféré".into()));
    }

    let step = SAMPLE.as_secs_f64();
    let samples = smoothed(&cumulative, smooth, step);
    let rate = steady_mbps(&cumulative, step);
    Ok(Throughput { mbps: rate, peak: peak_mbps(&cumulative, step, PEAK_WINDOW).max(rate), bytes, streams: load.streams, seconds, samples })
}

/// Débit de chaque tranche, moyenné sur les `window` dernières (comme le direct).
pub fn smoothed(cumulative: &[u64], window: usize, step: f64) -> Vec<f64> {
    let window = window.max(1);
    (0..cumulative.len())
        .map(|i| {
            let from = if i >= window { cumulative[i - window] } else { 0 };
            mbps(cumulative[i] - from, (i + 1).min(window) as f64 * step)
        })
        .collect()
}

/// Message pour une réponse 429, avec le délai d'attente annoncé.
fn rate_limited(resp: &Response) -> String {
    let wait = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .map(|s| format!("réessaie dans {} min", s.div_ceil(60).max(1)))
        .unwrap_or_else(|| "réessaie plus tard".into());
    format!("Cloudflare limite les gros transferts depuis ton adresse : {wait}, ou baisse --max-mb")
}

/// Vérifie la réponse ; `Ok(None)` = erreur passagère, à retenter.
fn checked(sent: reqwest::Result<Response>, shared: &Shared) -> Result<Option<Response>, String> {
    match sent {
        Ok(resp) if resp.status() == StatusCode::TOO_MANY_REQUESTS => {
            let msg = rate_limited(&resp);
            shared.halt(msg.clone());
            Err(msg)
        }
        Ok(resp) if resp.status().is_success() => Ok(Some(resp)),
        Ok(resp) => Err(format!("le serveur a répondu {}", resp.status())),
        // Connexion refusée, délai, coupure : passager, on retente (borné par RETRIES).
        Err(_) => Ok(None),
    }
}

async fn download(client: &Client, base: &str, shared: &Shared) -> Result<(), String> {
    let mut failures = 0;
    while !shared.stopped() {
        let sent = client.get(format!("{base}/__down?bytes={DOWN_CHUNK}")).send().await;
        let Some(resp) = checked(sent, shared)? else {
            failures += 1;
            if failures > RETRIES {
                return Err("trop d'erreurs réseau pendant le téléchargement".into());
            }
            tokio::time::sleep(RETRY_GAP).await;
            continue;
        };
        let mut body = resp.bytes_stream();
        while let Some(chunk) = body.next().await {
            match chunk {
                Ok(c) => {
                    shared.done.fetch_add(c.len() as u64, Ordering::Relaxed);
                    failures = 0;
                }
                // Coupure en cours de corps : on recommence une requête, avec la même limite.
                Err(_) => {
                    failures += 1;
                    if failures > RETRIES {
                        return Err("trop d'erreurs réseau pendant le téléchargement".into());
                    }
                    tokio::time::sleep(RETRY_GAP).await;
                    break;
                }
            }
            if shared.stopped() {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// `timeout` : délai d'une requête. Long, pour les lignes lentes ; un serveur figé est repéré
/// autrement (plus aucune confirmation depuis `STALL`).
async fn upload(client: &Client, base: &str, shared: &Shared, timeout: Duration) -> Result<(), String> {
    let body = Bytes::from((0..UP_CHUNK).map(|i| (i % 251) as u8).collect::<Vec<_>>());
    let mut failures = 0;
    while !shared.stopped() {
        let sent = client
            .post(format!("{base}/__up"))
            .header("Content-Type", "application/octet-stream")
            .timeout(timeout)
            .body(Body::from(body.clone()))
            .send()
            .await;
        match checked(sent, shared)? {
            Some(_) => {
                failures = 0;
                shared.done.fetch_add(UP_CHUNK as u64, Ordering::Relaxed);
            }
            None => {
                failures += 1;
                if failures > RETRIES {
                    return Err("le serveur ne confirme plus les envois".into());
                }
                tokio::time::sleep(RETRY_GAP).await;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoothing_spreads_bursty_confirmations() {
        // 2 Mo confirmés une tranche sur deux : 80 Mbit/s en moyenne
        let cumulative = [0, 2_000_000, 2_000_000, 4_000_000, 4_000_000, 6_000_000];
        let s = smoothed(&cumulative, 2, 0.1);
        assert_eq!(s.len(), 6);
        assert!(s[2..].iter().all(|v| (v - 80.0).abs() < 1e-9), "{s:?}");
    }

    #[test]
    fn window_of_one_is_per_sample_rate() {
        assert_eq!(smoothed(&[1_250_000, 2_500_000], 1, 0.1), vec![100.0, 100.0]);
    }
}

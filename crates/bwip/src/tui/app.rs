//! État de la TUI, nourri par les événements de `bwip-core`.

use std::time::{Duration, Instant};

use bwip_core::*;

use crate::store::{Config, Entry, Palette};

/// Durée du décryptage des valeurs à la fin du test.
pub const DECODE: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Main,
    History,
    Trace,
}

pub struct App {
    pub palette: Palette,
    pub privacy: bool,
    pub animate: bool,
    pub view: View,
    pub phase: Option<Phase>,
    pub running: bool,
    pub connection: Option<Connection>,
    pub dns: Option<Dns>,
    pub down: Vec<f64>,
    pub up: Vec<f64>,
    pub latency: Vec<(f64, f64, Phase)>,
    pub loss: Option<Loss>,
    pub hops: Vec<Hop>,
    pub mtu: Option<Mtu>,
    pub skipped: Vec<Skipped>,
    pub report: Option<Report>,
    pub error: Option<String>,
    pub decode_from: Option<Instant>,
    pub history: Vec<Entry>,
    pub selected: usize,
    pub notice: Option<String>,
    /// Échantillons attendus par sens (durée / 100 ms), pour faire avancer le tracé.
    pub expected: usize,
}

impl App {
    pub fn new(cfg: &Config, animate: bool, expected: usize) -> Self {
        Self {
            palette: cfg.palette,
            privacy: cfg.privacy,
            animate,
            view: View::Main,
            phase: None,
            running: false,
            connection: None,
            dns: None,
            down: Vec::new(),
            up: Vec::new(),
            latency: Vec::new(),
            loss: None,
            hops: Vec::new(),
            mtu: None,
            skipped: Vec::new(),
            report: None,
            error: None,
            decode_from: None,
            history: Vec::new(),
            selected: 0,
            notice: None,
            expected,
        }
    }

    /// Efface les mesures pour un nouveau test.
    pub fn restart(&mut self) {
        let keep = (self.palette, self.privacy, self.animate, std::mem::take(&mut self.history), self.expected);
        let cfg = Config { palette: keep.0, privacy: keep.1 };
        *self = App::new(&cfg, keep.2, keep.4);
        self.history = keep.3;
        self.running = true;
    }

    pub fn apply(&mut self, e: Event) {
        match e {
            Event::Phase { phase } => self.phase = Some(phase),
            Event::Connection { connection } => self.connection = Some(connection),
            Event::Dns { dns } => self.dns = Some(dns),
            Event::Latency { t, ms, phase } => self.latency.push((t, ms, phase)),
            Event::Throughput { direction: Direction::Down, mbps, .. } => self.down.push(mbps),
            Event::Throughput { direction: Direction::Up, mbps, .. } => self.up.push(mbps),
            Event::Loss { loss } => self.loss = Some(loss),
            Event::Hop { hop } => self.hops.push(hop),
            Event::Mtu { mtu } => self.mtu = Some(mtu),
            Event::Skipped { skipped } => self.skipped.push(skipped),
            Event::Done { report } => {
                self.down = report.download.as_ref().map(|d| d.samples.clone()).unwrap_or_default();
                self.up = report.upload.as_ref().map(|u| u.samples.clone()).unwrap_or_default();
                self.hops = report.trace.clone();
                self.report = Some(*report);
                self.running = false;
                self.phase = None;
                self.decode_from = self.animate.then(Instant::now);
            }
            Event::Failed { message } => {
                self.error = Some(message);
                self.running = false;
                self.phase = None;
            }
        }
    }

    /// Débit affiché : le résultat final, sinon la moyenne des 5 dernières tranches.
    pub fn rate(&self, dir: Direction) -> Option<f64> {
        if let Some(r) = &self.report {
            return match dir {
                Direction::Down => r.download.as_ref().map(|d| d.mbps),
                Direction::Up => r.upload.as_ref().map(|u| u.mbps),
            };
        }
        let s = if dir == Direction::Down { &self.down } else { &self.up };
        let tail = &s[s.len().saturating_sub(5)..];
        (!tail.is_empty()).then(|| tail.iter().sum::<f64>() / tail.len() as f64)
    }

    pub fn peak(&self, dir: Direction) -> Option<(f64, usize)> {
        let r = self.report.as_ref()?;
        let t = if dir == Direction::Down { r.download.as_ref() } else { r.upload.as_ref() }?;
        Some((t.peak, t.streams))
    }

    fn medians(&self, keep: impl Fn(Phase) -> bool) -> Option<f64> {
        let v: Vec<f64> = self.latency.iter().filter(|(_, _, p)| keep(*p)).map(|(_, ms, _)| *ms).collect();
        bwip_core::stats::stats(&v).map(|s| s.median)
    }

    pub fn idle_ms(&self) -> Option<f64> {
        self.report.as_ref().and_then(|r| r.latency.idle.map(|s| s.median)).or_else(|| self.medians(|p| p == Phase::Idle))
    }

    pub fn loaded_ms(&self) -> Option<f64> {
        if let Some(r) = &self.report {
            return [r.latency.loaded_down, r.latency.loaded_up].into_iter().flatten().map(|s| s.median).reduce(f64::max);
        }
        [self.medians(|p| p == Phase::Download), self.medians(|p| p == Phase::Upload)].into_iter().flatten().reduce(f64::max)
    }

    pub fn jitter_ms(&self) -> Option<f64> {
        self.report.as_ref().and_then(|r| r.latency.idle.map(|s| s.jitter))
    }

    pub fn grade(&self) -> Option<Grade> {
        self.report.as_ref().and_then(|r| r.latency.grade)
    }

    /// Avancement du décryptage (0 → 1), `None` une fois fini.
    pub fn decoding(&self) -> Option<f64> {
        let p = self.decode_from?.elapsed().as_secs_f64() / DECODE.as_secs_f64();
        (p < 1.0).then_some(p)
    }

    /// Raison pour laquelle une phase n'a pas été mesurée.
    pub fn skipped(&self, phase: Phase) -> Option<&str> {
        self.skipped.iter().find(|s| s.phase == phase).map(|s| s.reason.as_str())
    }
}

/// Remplace les chiffres pas encore « décryptés » par des glyphes qui défilent.
pub fn scramble(text: &str, progress: f64, seed: u64) -> String {
    const GLYPHS: &[u8] = b"0123456789#%/<>*";
    let n = text.chars().count();
    let fixed = (progress * n as f64).floor() as usize;
    text.chars()
        .enumerate()
        .map(|(i, c)| {
            if i < fixed || !c.is_ascii_digit() {
                c
            } else {
                let k = (seed.wrapping_mul(6364136223846793005).wrapping_add(i as u64 * 1442695040888963407) >> 33) as usize;
                GLYPHS[k % GLYPHS.len()] as char
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scramble_keeps_separators_and_reveals_left_to_right() {
        let s = scramble("412,6", 0.0, 7);
        assert_eq!(s.chars().nth(3), Some(','));
        assert_eq!(scramble("412,6", 1.0, 7), "412,6");
        assert!(scramble("412,6", 0.6, 7).starts_with("412"));
    }

    #[test]
    fn live_rate_averages_last_samples() {
        let mut app = App::new(&Config::default(), false, 80);
        for v in [10.0, 100.0, 100.0, 100.0, 100.0, 100.0] {
            app.apply(Event::Throughput { direction: Direction::Down, t: 0.0, mbps: v });
        }
        assert_eq!(app.rate(Direction::Down), Some(100.0));
        assert_eq!(app.rate(Direction::Up), None);
    }

    #[test]
    fn restart_keeps_preferences_and_history() {
        let mut app = App::new(&Config { palette: Palette::Ambre, privacy: true }, true, 80);
        app.down.push(1.0);
        app.restart();
        assert!(app.down.is_empty() && app.running);
        assert_eq!(app.palette, Palette::Ambre);
        assert!(app.privacy);
    }
}

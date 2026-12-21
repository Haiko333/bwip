//! Types partagés par la TUI, la CLI et le web : événements en direct et rapport final.

use serde::{Deserialize, Serialize};

/// Étape du test, dans l'ordre d'exécution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Meta,
    Dns,
    Idle,
    Download,
    Upload,
    Loss,
    Trace,
    Mtu,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Meta => "connexion",
            Phase::Dns => "dns",
            Phase::Idle => "latence au repos",
            Phase::Download => "téléchargement",
            Phase::Upload => "envoi",
            Phase::Loss => "perte de paquets",
            Phase::Trace => "chemin",
            Phase::Mtu => "mtu",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Down,
    Up,
}

/// Ce que Cloudflare et le système disent de la connexion.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Connection {
    pub client_ip: Option<String>,
    pub isp: Option<String>,
    pub asn: Option<u32>,
    pub city: Option<String>,
    pub country: Option<String>,
    /// Code IATA du point de présence Cloudflare (ex. CDG).
    pub colo: Option<String>,
    pub colo_city: Option<String>,
    pub tls: Option<String>,
    pub http: Option<String>,
    /// Interface locale utilisée pour joindre le serveur.
    pub interface: Option<String>,
    pub local_ip: Option<String>,
    pub vpn: bool,
    /// Adresse IPv4 du serveur sondé en ICMP.
    pub server_ip: Option<String>,
}

/// Statistiques d'une série de mesures, en millisecondes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub min: f64,
    pub median: f64,
    pub mean: f64,
    pub max: f64,
    /// Moyenne des écarts entre mesures successives.
    pub jitter: f64,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Throughput {
    /// Débit retenu, après la montée en charge.
    pub mbps: f64,
    /// Meilleure fenêtre de 500 ms.
    pub peak: f64,
    pub bytes: u64,
    pub streams: usize,
    pub seconds: f64,
    /// Échantillons de 100 ms, en Mbit/s, pour redessiner le graphe.
    pub samples: Vec<f64>,
}

/// Note de bufferbloat : hausse de latence quand la ligne est chargée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Grade {
    #[serde(rename = "A+")]
    APlus,
    A,
    B,
    C,
    D,
    F,
}

impl Grade {
    pub fn as_str(self) -> &'static str {
        match self {
            Grade::APlus => "A+",
            Grade::A => "A",
            Grade::B => "B",
            Grade::C => "C",
            Grade::D => "D",
            Grade::F => "F",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Latency {
    pub idle: Option<Stats>,
    pub loaded_down: Option<Stats>,
    pub loaded_up: Option<Stats>,
    /// Hausse de la médiane sous charge (pire des deux sens), en ms.
    pub increase: Option<f64>,
    pub grade: Option<Grade>,
    /// Pourquoi la note manque, quand elle manque (charge trop courte…).
    #[serde(default)]
    pub note: Option<String>,
    /// Toutes les mesures, dans l'ordre : (secondes depuis le début, ms, phase).
    pub timeline: Vec<(f64, f64, Phase)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dns {
    /// Résolution d'un nom jamais demandé (le résolveur doit aller chercher la réponse).
    pub cold_ms: f64,
    /// Résolution du nom du serveur, probablement en cache.
    pub warm_ms: Option<f64>,
    pub resolver: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loss {
    pub sent: u32,
    pub received: u32,
    pub percent: f64,
    /// Temps d'aller-retour ICMP des réponses reçues.
    pub rtt: Option<Stats>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hop {
    pub ttl: u8,
    pub addr: Option<String>,
    pub rtt_ms: Option<f64>,
    /// Le serveur lui-même a répondu.
    pub reached: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mtu {
    pub bytes: u16,
    /// MTU annoncé par un routeur (`true`) ou déduit par recherche (`false`).
    pub announced: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Good,
    Warn,
    Bad,
}

/// Lecture du test en français simple.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    pub level: Level,
    pub title: String,
    pub detail: String,
}

/// Une mesure qui n'a pas pu se faire, avec la raison à montrer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Skipped {
    pub phase: Phase,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Secondes Unix au début du test.
    pub started_at: u64,
    pub seconds: f64,
    pub server: String,
    pub connection: Connection,
    pub download: Option<Throughput>,
    pub upload: Option<Throughput>,
    pub latency: Latency,
    pub dns: Option<Dns>,
    pub loss: Option<Loss>,
    pub trace: Vec<Hop>,
    pub mtu: Option<Mtu>,
    pub skipped: Vec<Skipped>,
    pub verdict: Verdict,
}

impl Report {
    /// Copie sans ce qui identifie la personne : IP, FAI, lieu, interface, résolveur, routeurs.
    pub fn redacted(&self) -> Report {
        let mut r = self.clone();
        let c = &mut r.connection;
        c.client_ip = None;
        c.local_ip = None;
        c.isp = None;
        c.asn = None;
        c.city = None;
        c.country = None;
        c.interface = None;
        if let Some(d) = r.dns.as_mut() {
            d.resolver = None;
        }
        for hop in &mut r.trace {
            hop.addr = None;
        }
        r
    }
}

/// Ce qui se passe pendant le test, dans l'ordre.
// Quelques centaines d'événements par test : la taille des variantes ne compte pas.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Phase { phase: Phase },
    Connection { connection: Connection },
    Dns { dns: Dns },
    Latency { t: f64, ms: f64, phase: Phase },
    Throughput { direction: Direction, t: f64, mbps: f64 },
    Loss { loss: Loss },
    Hop { hop: Hop },
    Mtu { mtu: Mtu },
    Skipped { skipped: Skipped },
    Done { report: Box<Report> },
    Failed { message: String },
}

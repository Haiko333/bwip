//! bwip : test de débit et diagnostic réseau, dans le terminal (TUI) et le navigateur (`bwip web`).

mod cli;
mod format;
mod store;
mod tui;
mod web;

use std::io::IsTerminal;
use std::process::ExitCode;

use bwip_core::Options;
use clap::{Args, Parser, Subcommand};

use crate::cli::Output;
use crate::store::{Config, History, Palette};

#[derive(Parser)]
#[command(
    name = "bwip",
    version,
    about = "Test de débit et diagnostic réseau : débit, latence sous charge (bufferbloat), DNS, perte, chemin, MTU."
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    test: TestArgs,
    /// Mode texte, sans interface plein écran.
    #[arg(long, global = true)]
    cli: bool,
    /// Résultat en JSON sur la sortie standard.
    #[arg(long, conflicts_with = "csv")]
    json: bool,
    /// Résultat en CSV (en-tête + une ligne).
    #[arg(long)]
    csv: bool,
    /// Affiche les derniers tests enregistrés.
    #[arg(long, value_name = "N", num_args = 0..=1, default_missing_value = "20")]
    history: Option<usize>,
}

#[derive(Args, Clone)]
struct TestArgs {
    /// Serveur de test (compatible speed.cloudflare.com).
    #[arg(long, value_name = "URL", global = true, default_value = bwip_core::cloudflare::DEFAULT_BASE)]
    server: String,
    /// Durée maximale de chaque sens, en secondes.
    #[arg(long, value_name = "S", global = true, default_value_t = 8.0)]
    seconds: f64,
    /// Volume maximal par sens, en Mo. Cloudflare limite le volume par adresse IP (environ
    /// 250 Mo par heure) : au-delà, il refuse les tests pendant une heure.
    #[arg(long, value_name = "MO", global = true, default_value_t = 50)]
    max_mb: u64,
    /// Force l'IPv4 (par défaut : IPv6 si disponible).
    #[arg(short = '4', long, global = true)]
    ipv4: bool,
    /// Sans perte, chemin ni MTU (pas de sondes ICMP).
    #[arg(long, global = true)]
    no_diag: bool,
    /// N'enregistre pas le test dans l'historique.
    #[arg(long, global = true)]
    no_save: bool,
    /// Masque FAI, adresses IP, ville et routeurs.
    #[arg(long, global = true)]
    privacy: bool,
    /// Palette de couleurs.
    #[arg(long, value_enum, global = true)]
    palette: Option<Palette>,
    /// Sans animation.
    #[arg(long, global = true)]
    no_anim: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Ouvre l'interface web locale.
    Web {
        /// Port d'écoute (sur 127.0.0.1).
        #[arg(long, default_value_t = 7878)]
        port: u16,
        /// N'ouvre pas le navigateur.
        #[arg(long)]
        no_open: bool,
    },
}

impl TestArgs {
    fn options(&self) -> Result<Options, String> {
        if !(1.0..=60.0).contains(&self.seconds) {
            return Err("--seconds doit être entre 1 et 60".into());
        }
        if self.max_mb == 0 {
            return Err("--max-mb doit être supérieur à 0".into());
        }
        let url = reqwest_url_ok(&self.server).ok_or("--server doit être une URL http(s) valide, sans identifiants")?;
        Ok(Options {
            base: url,
            seconds: self.seconds,
            max_bytes: self.max_mb.saturating_mul(1_000_000),
            diagnostics: !self.no_diag,
            ipv4: self.ipv4,
            ..Options::default()
        })
    }

    fn config(&self) -> Config {
        let mut cfg = Config::load();
        if let Some(p) = self.palette {
            cfg.palette = p;
        }
        cfg.privacy |= self.privacy;
        cfg
    }
}

/// URL de serveur acceptable : http(s), avec un hôte, sans identifiants. Avertit si le test passe en clair.
fn reqwest_url_ok(s: &str) -> Option<String> {
    let url = bwip_core::Url::parse(s.trim()).ok()?;
    let host = url.host_str()?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let local = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    if url.scheme() == "http" && !local {
        eprintln!("attention : {url} est en clair (http) ; les résultats peuvent être altérés en chemin.");
    }
    Some(url.as_str().trim_end_matches('/').to_string())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Cli::parse();
    match run(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // Message vide : l'erreur a déjà été affichée (test incomplet en mode texte).
            if !e.is_empty() {
                eprintln!("bwip : {e}");
            }
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Cli) -> Result<(), String> {
    if let Some(n) = args.history {
        return print_history(n);
    }
    let options = args.test.options()?;
    let config = args.test.config();
    if let Some(Command::Web { port, no_open }) = args.command {
        let palette_forced = args.test.palette.is_some();
        return web::serve(web::Settings { options, config, palette_forced, port, open: !no_open, save: !args.test.no_save })
            .await
            .map_err(|e| e.to_string());
    }
    let output = if args.json {
        Some(Output::Json)
    } else if args.csv {
        Some(Output::Csv)
    } else if args.cli || !std::io::stdout().is_terminal() {
        Some(Output::Text)
    } else {
        None
    };
    match output {
        None => tui::run(tui::Settings { options, config, animate: !args.test.no_anim, save: !args.test.no_save })
            .await
            .map_err(|e| e.to_string()),
        Some(out) => headless(options, out, config.privacy, !args.test.no_save).await,
    }
}

async fn headless(options: Options, out: Output, privacy: bool, save: bool) -> Result<(), String> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(bwip_core::run(options, tx));
    while let Some(e) = rx.recv().await {
        if out == Output::Text {
            cli::progress(&e);
        }
    }
    let report = task.await.map_err(|e| e.to_string())??;
    if save {
        match History::open_default() {
            Ok(h) => {
                if let Err(e) = h.save(&report, privacy) {
                    eprintln!("historique non enregistré : {e}");
                }
            }
            Err(e) => eprintln!("historique indisponible : {e}"),
        }
    }
    cli::print(&report, out, privacy).map_err(|e| e.to_string())?;
    // Pour les scripts (cron…) : un test sans débit descendant est un échec.
    if report.download.is_none() { Err(String::new()) } else { Ok(()) }
}

fn print_history(n: usize) -> Result<(), String> {
    use crate::format::{date, fr, ms, rate};
    let h = History::open_default().map_err(|e| format!("historique indisponible : {e}"))?;
    let entries = h.recent(n).map_err(|e| e.to_string())?;
    if entries.is_empty() {
        println!("Aucun test enregistré.");
        return Ok(());
    }
    let opt = |v: Option<f64>, f: fn(f64) -> String| v.map(f).unwrap_or_else(|| "—".into());
    println!("{:<12} {:>9} {:>9} {:>8} {:>8} {:>5} {:>7}  serveur", "date", "↓ Mbit/s", "↑ Mbit/s", "repos", "charge", "note", "perte");
    for e in entries {
        println!(
            "{:<12} {:>9} {:>9} {:>8} {:>8} {:>5} {:>7}  {}",
            date(e.started_at),
            opt(e.down, rate),
            opt(e.up, rate),
            opt(e.idle_ms, |v| format!("{} ms", ms(v))),
            opt(e.loaded_ms, |v| format!("{} ms", ms(v))),
            e.grade.as_deref().unwrap_or("—"),
            opt(e.loss, |v| format!("{} %", fr(v, 1))),
            e.server
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::reqwest_url_ok;

    #[test]
    fn server_url_validation() {
        assert_eq!(reqwest_url_ok("https://speed.cloudflare.com/").as_deref(), Some("https://speed.cloudflare.com"));
        assert!(reqwest_url_ok("http://127.0.0.1:8080").is_some());
        assert!(reqwest_url_ok("https://user:pw@example.com").is_none());
        assert!(reqwest_url_ok("ftp://example.com").is_none());
        assert!(reqwest_url_ok("https://").is_none());
    }
}

//! La « lecture » du test : une phrase, puis ce que ça veut dire au quotidien.

use crate::model::{Grade, Level, Phase, Report, Verdict};

const LOSS_WARN: f64 = 1.0;
const SLOW_DOWN: f64 = 10.0;
const FAST_DOWN: f64 = 100.0;
const SLOW_UP: f64 = 5.0;

/// Même règle que l’affichage : entier dès 10, une décimale en dessous.
fn fmt(v: f64) -> String {
    let s = if v >= 10.0 { format!("{v:.0}") } else { format!("{v:.1}") };
    s.replace('.', ",")
}

/// Ce que permet le débit descendant, en usages concrets.
fn usage(down: f64) -> &'static str {
    match down {
        d if d >= FAST_DOWN => "La ligne tient la 4K et la visio sans problème",
        d if d >= 25.0 => "La ligne tient la HD et la visio",
        d if d >= SLOW_DOWN => "La ligne suffit pour la visio, mais la HD peut hésiter",
        _ => "La ligne est lente : visio et vidéo vont saccader",
    }
}

pub fn verdict(r: &Report) -> Verdict {
    let Some(down) = r.download.as_ref().map(|d| d.mbps) else {
        let why = r.skipped.iter().find(|s| s.phase == Phase::Download).map(|s| s.reason.as_str());
        let detail = match why {
            Some(reason) => format!("Le téléchargement n’a pas pu être mesuré : {reason}."),
            None => "Le téléchargement n’a pas pu être mesuré. Vérifie la connexion, ou essaie un autre serveur.".into(),
        };
        return Verdict { level: Level::Bad, title: "Test incomplet".into(), detail };
    };
    let loss = r.loss.as_ref().map(|l| l.percent).unwrap_or(0.0);
    let idle = r.latency.idle.map(|s| s.median);
    let loaded = [r.latency.loaded_down, r.latency.loaded_up]
        .into_iter()
        .flatten()
        .map(|s| s.median)
        .fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b))));
    let grade = r.latency.grade;
    let bloated = matches!(grade, Some(Grade::C | Grade::D | Grade::F));

    let mut detail = format!("{}.", usage(down));
    if let (true, Some(i), Some(l)) = (bloated, idle, loaded) {
        detail.push_str(&format!(
            " Mais quand elle est chargée, la latence passe de {} à {} ms : un appel ou une partie en ligne rame pendant un gros téléchargement. C’est du bufferbloat, souvent réglable sur la box (SQM ou QoS).",
            fmt(i),
            fmt(l)
        ));
    }
    match r.upload.as_ref().map(|u| u.mbps) {
        None => detail.push_str(" L’envoi n’a pas pu être mesuré."),
        Some(up) if up < SLOW_UP => detail.push_str(&format!(
            " L’envoi est faible ({} Mbit/s) : visio en HD, partage d’écran et sauvegardes en ligne vont peiner.",
            fmt(up)
        )),
        Some(_) => {}
    }
    if loss >= LOSS_WARN {
        detail.push_str(&format!(
            " {} % des paquets se perdent : attends-toi à des coupures en visio et en jeu. Essaie en filaire pour savoir si le Wi-Fi est en cause.",
            fmt(loss)
        ));
    }

    let slow_up = r.upload.as_ref().is_some_and(|u| u.mbps < SLOW_UP);
    let (level, title) = match (down < SLOW_DOWN, bloated, loss >= LOSS_WARN) {
        (_, _, true) => (Level::Bad, "Des paquets se perdent en route"),
        (true, _, _) => (Level::Bad, "Ligne lente"),
        (false, true, _) if down >= FAST_DOWN => (Level::Warn, "Rapide, mais la latence s’envole sous charge"),
        (false, true, _) => (Level::Warn, "Correcte, mais la latence s’envole sous charge"),
        (false, false, _) if slow_up => (Level::Warn, "Bon débit descendant, envoi faible"),
        (false, false, _) if down >= FAST_DOWN => (Level::Good, "Ligne rapide et réactive"),
        _ => (Level::Good, "Ligne saine"),
    };
    Verdict { level, title: title.into(), detail }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn stats(median: f64) -> Stats {
        Stats { min: median, median, mean: median, max: median, jitter: 1.0, count: 10 }
    }

    fn report(down: Option<f64>, idle: f64, loaded: f64, loss: f64) -> Report {
        let grade = crate::stats::grade(loaded - idle);
        Report {
            started_at: 0,
            seconds: 9.0,
            server: "test".into(),
            connection: Connection::default(),
            download: down.map(|mbps| Throughput { mbps, peak: mbps, bytes: 0, streams: 6, seconds: 8.0, samples: vec![] }),
            upload: None,
            latency: Latency {
                idle: Some(stats(idle)),
                loaded_down: Some(stats(loaded)),
                loaded_up: None,
                increase: Some(loaded - idle),
                grade: Some(grade),
                note: None,
                timeline: vec![],
            },
            dns: None,
            loss: Some(Loss { sent: 50, received: 50, percent: loss, rtt: None }),
            trace: vec![],
            mtu: None,
            skipped: vec![],
            verdict: Verdict { level: Level::Good, title: String::new(), detail: String::new() },
        }
    }

    #[test]
    fn fast_line_with_bufferbloat_warns_with_numbers() {
        let v = verdict(&report(Some(412.6), 14.0, 96.0, 0.0));
        assert_eq!(v.level, Level::Warn);
        assert_eq!(v.title, "Rapide, mais la latence s’envole sous charge");
        assert!(v.detail.contains("de 14 à 96 ms"), "{}", v.detail);
    }

    #[test]
    fn fast_and_steady_line_is_good() {
        let v = verdict(&report(Some(900.0), 8.0, 12.0, 0.0));
        assert_eq!(v.level, Level::Good);
        assert_eq!(v.title, "Ligne rapide et réactive");
    }

    #[test]
    fn loss_wins_over_everything() {
        let v = verdict(&report(Some(900.0), 8.0, 12.0, 4.0));
        assert_eq!(v.level, Level::Bad);
        assert!(v.detail.contains("4,0 %"));
    }

    #[test]
    fn missing_download_is_incomplete() {
        assert_eq!(verdict(&report(None, 8.0, 12.0, 0.0)).title, "Test incomplet");
    }

    #[test]
    fn incomplete_test_gives_the_real_reason() {
        let mut r = report(None, 8.0, 12.0, 0.0);
        r.skipped.push(Skipped { phase: Phase::Download, reason: "Cloudflare limite les gros transferts".into() });
        assert!(verdict(&r).detail.contains("Cloudflare limite"));
    }

    #[test]
    fn weak_upload_is_flagged() {
        let mut r = report(Some(500.0), 8.0, 10.0, 0.0);
        r.upload = Some(Throughput { mbps: 1.0, peak: 1.0, bytes: 0, streams: 4, seconds: 8.0, samples: vec![] });
        let v = verdict(&r);
        assert_eq!(v.title, "Bon débit descendant, envoi faible");
        assert_eq!(v.level, Level::Warn);
        assert!(v.detail.contains("1,0 Mbit/s"), "{}", v.detail);
    }

    #[test]
    fn missing_upload_is_said() {
        assert!(verdict(&report(Some(500.0), 8.0, 10.0, 0.0)).detail.contains("L’envoi n’a pas pu être mesuré"));
    }

    #[test]
    fn slow_line_is_bad() {
        assert_eq!(verdict(&report(Some(4.0), 30.0, 40.0, 0.0)).title, "Ligne lente");
    }
}

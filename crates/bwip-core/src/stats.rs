//! Calculs purs : statistiques, débit, note de bufferbloat.

use crate::model::{Grade, Stats};

/// Statistiques d'une série (ms). `None` si la série est vide.
pub fn stats(values: &[f64]) -> Option<Stats> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let median = if n % 2 == 1 { sorted[n / 2] } else { (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0 };
    let jitter = if n > 1 { values.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (n - 1) as f64 } else { 0.0 };
    Some(Stats { min: sorted[0], median, mean: values.iter().sum::<f64>() / n as f64, max: sorted[n - 1], jitter, count: n })
}

/// Mbit/s pour `bytes` octets en `seconds` secondes.
pub fn mbps(bytes: u64, seconds: f64) -> f64 {
    if seconds <= 0.0 { 0.0 } else { bytes as f64 * 8.0 / seconds / 1e6 }
}

/// Débit retenu à partir des octets cumulés échantillonnés à pas régulier.
///
/// On ignore le premier quart (montée en charge de TCP) et on prend le débit moyen du reste.
/// `cumulative[i]` = octets reçus à la fin de l'échantillon i, `step` = durée d'un échantillon.
pub fn steady_mbps(cumulative: &[u64], step: f64) -> f64 {
    let n = cumulative.len();
    if n == 0 {
        return 0.0;
    }
    if n < 4 {
        return mbps(cumulative[n - 1], n as f64 * step);
    }
    let skip = n / 4;
    let bytes = cumulative[n - 1] - cumulative[skip - 1];
    mbps(bytes, (n - skip) as f64 * step)
}

/// Meilleur débit sur une fenêtre glissante de `window` échantillons, hors montée en charge.
///
/// Comme pour [`steady_mbps`], le premier quart est ignoré : en envoi, les tampons du système
/// se remplissent d'abord et gonfleraient le pic.
pub fn peak_mbps(cumulative: &[u64], step: f64, window: usize) -> f64 {
    let skip = cumulative.len() / 4;
    let tail = &cumulative[skip.saturating_sub(1)..];
    if tail.len() <= window || window == 0 {
        return steady_mbps(cumulative, step);
    }
    tail.windows(window + 1).map(|w| mbps(w[window] - w[0], window as f64 * step)).fold(0.0, f64::max)
}

/// Note selon la hausse de latence sous charge (barème proche de celui de Waveform).
pub fn grade(increase_ms: f64) -> Grade {
    match increase_ms {
        x if x < 5.0 => Grade::APlus,
        x if x < 30.0 => Grade::A,
        x if x < 60.0 => Grade::B,
        x if x < 200.0 => Grade::C,
        x if x < 400.0 => Grade::D,
        _ => Grade::F,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_of_empty_series_is_none() {
        assert!(stats(&[]).is_none());
    }

    #[test]
    fn stats_median_jitter_and_bounds() {
        let s = stats(&[10.0, 14.0, 12.0, 20.0]).unwrap();
        assert_eq!(s.min, 10.0);
        assert_eq!(s.max, 20.0);
        assert_eq!(s.median, 13.0);
        assert_eq!(s.mean, 14.0);
        // |14-10| + |12-14| + |20-12| = 14, sur 3 écarts
        assert!((s.jitter - 14.0 / 3.0).abs() < 1e-9);
        assert_eq!(s.count, 4);
    }

    #[test]
    fn single_value_has_no_jitter() {
        assert_eq!(stats(&[7.0]).unwrap().jitter, 0.0);
    }

    #[test]
    fn mbps_converts_bytes_per_second() {
        assert_eq!(mbps(12_500_000, 1.0), 100.0);
        assert_eq!(mbps(1, 0.0), 0.0);
    }

    #[test]
    fn steady_rate_ignores_slow_start() {
        // 4 échantillons de 0,1 s : 0,1 Mo puis 1,25 Mo par échantillon
        let cumulative = [100_000, 1_350_000, 2_600_000, 3_850_000];
        assert!((steady_mbps(&cumulative, 0.1) - 100.0).abs() < 1e-6);
    }

    #[test]
    fn peak_is_best_window_after_ramp_up() {
        // Rafale de 5 Mo au départ (tampons), puis 1,25 Mo puis 0,1 Mo par échantillon
        let cumulative = [5_000_000, 5_100_000, 6_350_000, 6_450_000, 6_550_000, 6_650_000, 6_750_000, 6_850_000];
        assert!((peak_mbps(&cumulative, 0.1, 1) - 100.0).abs() < 1e-6);
    }

    #[test]
    fn grade_boundaries() {
        assert_eq!(grade(0.0), Grade::APlus);
        assert_eq!(grade(5.0), Grade::A);
        assert_eq!(grade(30.0), Grade::B);
        assert_eq!(grade(82.0), Grade::C);
        assert_eq!(grade(200.0), Grade::D);
        assert_eq!(grade(400.0), Grade::F);
    }
}

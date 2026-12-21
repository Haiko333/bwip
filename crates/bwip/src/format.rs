//! Mise en forme partagée par la CLI et la TUI : nombres à la française, confidentialité.

/// Nombre avec virgule décimale (`412,6`).
pub fn fr(v: f64, decimals: usize) -> String {
    format!("{v:.decimals$}").replace('.', ",")
}

/// Débit : une décimale sous 1000, aucune au-delà.
pub fn rate(mbps: f64) -> String {
    if mbps >= 1000.0 { fr(mbps, 0) } else { fr(mbps, 1) }
}

/// Latence en ms : entier au-delà de 10 ms, une décimale en dessous.
pub fn ms(v: f64) -> String {
    if v >= 10.0 { fr(v, 0) } else { fr(v, 1) }
}

/// « 1 saut », « 7 sauts ».
pub fn hops(n: usize) -> String {
    format!("{n} saut{}", if n > 1 { "s" } else { "" })
}

/// Valeur masquée en mode confidentialité.
pub const HIDDEN: &str = "•••";

pub fn private(value: Option<&str>, privacy: bool) -> String {
    match (value, privacy) {
        (_, true) => HIDDEN.to_string(),
        (Some(v), false) => v.to_string(),
        (None, false) => "—".to_string(),
    }
}

fn local(unix: u64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::from_timestamp(i64::try_from(unix).ok()?, 0).map(|d| d.with_timezone(&chrono::Local))
}

/// Heure locale `HH:MM` d'un horodatage Unix.
pub fn clock(unix: u64) -> String {
    local(unix).map(|d| d.format("%H:%M").to_string()).unwrap_or_else(|| "—".into())
}

/// Date locale `JJ/MM HH:MM`, pour l'historique.
pub fn date(unix: u64) -> String {
    local(unix).map(|d| d.format("%d/%m %H:%M").to_string()).unwrap_or_else(|| "—".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_decimal_comma() {
        assert_eq!(fr(412.63, 1), "412,6");
        assert_eq!(rate(1234.5), "1234");
        assert_eq!(rate(87.44), "87,4");
        assert_eq!(ms(96.4), "96");
        assert_eq!(ms(3.24), "3,2");
    }

    #[test]
    fn hops_plural() {
        assert_eq!(hops(1), "1 saut");
        assert_eq!(hops(7), "7 sauts");
    }

    #[test]
    fn privacy_masks_everything() {
        assert_eq!(private(Some("Free"), true), HIDDEN);
        assert_eq!(private(Some("Free"), false), "Free");
        assert_eq!(private(None, false), "—");
    }

    #[test]
    fn date_has_day_month_and_time() {
        let d = date(1_797_710_640);
        assert_eq!(d.len(), "19/12 20:04".len(), "{d}");
        assert!(d.starts_with("19/12") || d.starts_with("20/12"), "{d}");
    }
}

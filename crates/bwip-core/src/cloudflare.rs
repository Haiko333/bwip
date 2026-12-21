//! Points d'accès publics de speed.cloudflare.com : métadonnées, latence HTTP.

use std::time::{Duration, Instant};

use reqwest::Client;
use reqwest::header::HeaderMap;
use serde::Deserialize;

use crate::model::Connection;

pub const DEFAULT_BASE: &str = "https://speed.cloudflare.com";
pub const HOST: &str = "speed.cloudflare.com";

/// Client HTTP pour les mesures. Un client distinct sert aux sondes de latence pendant la charge,
/// pour qu'elles ne passent pas par les connexions déjà saturées.
pub fn client(ipv4: bool) -> reqwest::Result<Client> {
    let builder = Client::builder();
    let builder = if ipv4 { builder.local_address(std::net::IpAddr::from([0, 0, 0, 0])) } else { builder };
    builder
        .user_agent(concat!("bwip/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(5))
        .pool_max_idle_per_host(16)
        .build()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    client_ip: Option<String>,
    asn: Option<u32>,
    as_organization: Option<String>,
    city: Option<String>,
    country: Option<String>,
    colo: Option<Colo>,
}

#[derive(Deserialize)]
struct Colo {
    iata: Option<String>,
    city: Option<String>,
}

/// Taille maximale lue pour `/meta` et `/cdn-cgi/trace` : un serveur hostile (`--server`) ne
/// doit pas pouvoir remplir la mémoire.
const MAX_META: usize = 64 * 1024;
/// Longueur maximale d'un champ texte venu du serveur.
const MAX_FIELD: usize = 80;

/// Lit un corps de réponse en refusant au-delà de `MAX_META` octets.
async fn capped_body(resp: reqwest::Response) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = futures_util::StreamExt::next(&mut stream).await {
        body.extend_from_slice(&chunk.map_err(|e| e.to_string())?);
        if body.len() > MAX_META {
            return Err("réponse trop grosse".into());
        }
    }
    Ok(body)
}

/// Texte affichable : sans caractère de contrôle (séquences d'échappement du terminal), tronqué.
pub fn clean(text: Option<String>) -> Option<String> {
    let t: String = text?.chars().filter(|c| !c.is_control()).take(MAX_FIELD).collect();
    let t = t.trim().to_string();
    (!t.is_empty()).then_some(t)
}

/// FAI, ASN, ville, point de présence (`/meta`) puis TLS et HTTP (`/cdn-cgi/trace`).
pub async fn connection(client: &Client, base: &str) -> Result<Connection, String> {
    // `/meta` ne répond qu'avec un Referer du site de test.
    let resp = client
        .get(format!("{base}/meta"))
        .header("Referer", format!("{base}/"))
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let meta: Meta = serde_json::from_slice(&capped_body(resp).await?).map_err(|e| format!("réponse /meta illisible : {e}"))?;
    let trace = match client.get(format!("{base}/cdn-cgi/trace")).timeout(Duration::from_secs(8)).send().await {
        Ok(resp) => capped_body(resp).await.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default(),
        Err(_) => String::new(),
    };
    let field = |k: &str| clean(trace.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=').map(str::to_string)));
    let warp = field("warp").is_some_and(|w| w != "off");
    Ok(Connection {
        client_ip: clean(meta.client_ip),
        isp: clean(meta.as_organization),
        asn: meta.asn,
        city: clean(meta.city),
        country: clean(meta.country),
        colo: clean(meta.colo.as_ref().and_then(|c| c.iata.clone())),
        colo_city: clean(meta.colo.and_then(|c| c.city)),
        tls: field("tls").map(|t| t.replace("TLSv", "")),
        http: field("http"),
        vpn: warp,
        ..Connection::default()
    })
}

/// Temps passé côté serveur d'après `Server-Timing` (`cfSpeedEdge`, `cfSpeedWorker`), en ms.
pub fn server_time_ms(headers: &HeaderMap) -> f64 {
    headers
        .get_all("server-timing")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter(|entry| entry.trim_start().starts_with("cfSpeed"))
        .filter_map(|entry| entry.split(';').find_map(|p| p.trim().strip_prefix("dur=")?.parse::<f64>().ok()))
        .sum()
}

/// Une mesure de latence : temps jusqu'aux en-têtes d'une requête vide, moins le temps serveur.
pub async fn latency_ms(client: &Client, base: &str) -> reqwest::Result<f64> {
    let start = Instant::now();
    let resp = client.get(format!("{base}/__down?bytes=0")).timeout(Duration::from_secs(5)).send().await?.error_for_status()?;
    let ttfb = start.elapsed().as_secs_f64() * 1e3;
    let server = server_time_ms(resp.headers());
    let _ = resp.bytes().await;
    Ok((ttfb - server).max(0.1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn server_time_sums_cloudflare_entries_only() {
        let mut h = HeaderMap::new();
        h.append("server-timing", HeaderValue::from_static("cfSpeedEdge;dur=5, cfSpeedWorker;dur=21"));
        h.append("server-timing", HeaderValue::from_static("cfL4;desc=\"?proto=TCP&rtt=4926\""));
        assert_eq!(server_time_ms(&h), 26.0);
    }

    #[test]
    fn clean_strips_terminal_escapes_and_truncates() {
        assert_eq!(clean(Some("Free\u{1b}]52;c;ZXZpbA==\u{7}SAS".into())).as_deref(), Some("Free]52;c;ZXZpbA==SAS"));
        assert_eq!(clean(Some("a\nb".into())).as_deref(), Some("ab"));
        assert_eq!(clean(Some("x".repeat(500))).map(|s| s.len()), Some(MAX_FIELD));
        assert_eq!(clean(Some("  \u{7} ".into())), None);
    }

    #[test]
    fn server_time_without_header_is_zero() {
        assert_eq!(server_time_ms(&HeaderMap::new()), 0.0);
    }
}

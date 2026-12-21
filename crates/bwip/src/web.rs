//! `bwip web` : la page Console servie en local, mesures poussées en direct (SSE).
//!
//! Le serveur n'écoute que sur 127.0.0.1. Il refuse les requêtes dont l'en-tête `Host` n'est pas
//! local (rattachement DNS) et celles qu'un autre site déclencherait (`Sec-Fetch-Site`, `Origin`).
//! Les routes `/api/*` exigent en plus un jeton tiré au démarrage et transmis dans l'URL ouverte :
//! un autre processus local ou un vieux navigateur sans `Sec-Fetch-Site` ne peut pas les appeler.

use std::convert::Infallible;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use bwip_core::{Event, Options};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::UnboundedReceiverStream;

use crate::store::{Config, History};

const INDEX: &str = include_str!("../web/index.html");
const APP_JS: &str = include_str!("../web/app.js");
const FONT: &[u8] = include_bytes!("../web/fonts/martian-mono.woff2");
const HISTORY_LEN: usize = 30;

pub struct Settings {
    pub options: Options,
    pub config: Config,
    /// `--palette` passé en ligne de commande : il l'emporte sur la palette mémorisée par la page.
    pub palette_forced: bool,
    pub port: u16,
    pub open: bool,
    pub save: bool,
}

struct AppState {
    options: Options,
    config: Config,
    palette_forced: bool,
    save: bool,
    port: u16,
    token: String,
    busy: AtomicBool,
}

type Shared = Arc<AppState>;

pub async fn serve(s: Settings) -> std::io::Result<()> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, s.port));
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| std::io::Error::new(e.kind(), format!("port {} indisponible ({e}) : essaie --port", s.port)))?;
    let port = listener.local_addr()?.port();
    let token = new_token();
    let state = Arc::new(AppState {
        options: s.options,
        config: s.config,
        palette_forced: s.palette_forced,
        save: s.save,
        port,
        token: token.clone(),
        busy: AtomicBool::new(false),
    });
    let app = Router::new()
        .route("/", get(|| async { asset(INDEX, "text/html; charset=utf-8") }))
        .route("/app.js", get(|| async { asset(APP_JS, "text/javascript; charset=utf-8") }))
        .route(
            "/fonts/martian-mono.woff2",
            get(|| async { ([(header::CONTENT_TYPE, "font/woff2"), (header::CACHE_CONTROL, "max-age=86400")], FONT) }),
        )
        .route("/api/config", get(config))
        .route("/api/history", get(history))
        .route("/api/run", get(run_test))
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state);

    let url = format!("http://127.0.0.1:{port}/?t={token}");
    eprintln!("bwip web : {url}  (Ctrl+C pour arrêter)");
    if s.open {
        open_browser(&url);
    }
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

fn asset(body: &'static str, kind: &'static str) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "no-cache")], body)
}

/// Requête légitime : `Host` local, et pas envoyée par un autre site.
fn allowed(headers: &HeaderMap, port: u16) -> bool {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let local_hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !local_hosts.iter().any(|h| h == host) {
        return false;
    }
    if headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()).is_some_and(|v| v == "cross-site" || v == "same-site") {
        return false;
    }
    match headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) {
        None => true,
        Some(origin) => local_hosts.iter().any(|h| origin == format!("http://{h}")),
    }
}

/// Jeton aléatoire de 128 bits (graines aléatoires de `RandomState`, tirées par l'OS).
fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let part = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        h.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

/// Jeton présent dans l'en-tête `X-Bwip-Token` ou le paramètre `t` (EventSource n'envoie pas d'en-tête).
fn has_token(req: &Request, token: &str) -> bool {
    let header = req.headers().get("x-bwip-token").and_then(|v| v.to_str().ok());
    let query = req.uri().query().unwrap_or("").split('&').find_map(|kv| kv.strip_prefix("t="));
    [header, query].into_iter().flatten().any(|t| constant_eq(t.as_bytes(), token.as_bytes()))
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn guard(State(s): State<Shared>, req: Request, next: Next) -> Response {
    if !allowed(req.headers(), s.port) {
        return (StatusCode::FORBIDDEN, "requête refusée : bwip web n'accepte que la page locale").into_response();
    }
    if req.uri().path().starts_with("/api/") && !has_token(&req, &s.token) {
        return (StatusCode::FORBIDDEN, "jeton manquant : ouvre l'adresse affichée par bwip web").into_response();
    }
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().expect("valeur d'en-tête valide"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'".parse().expect("valeur d'en-tête valide"),
    );
    resp
}

async fn config(State(s): State<Shared>) -> impl IntoResponse {
    axum::Json(serde_json::json!({
        "palette": s.config.palette,
        "palette_forced": s.palette_forced,
        "privacy": s.config.privacy,
        "seconds": s.options.seconds,
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn history(State(s): State<Shared>) -> Response {
    if !s.save {
        return axum::Json(Vec::<crate::store::Entry>::new()).into_response();
    }
    let entries = tokio::task::spawn_blocking(|| History::open_default().and_then(|h| h.recent(HISTORY_LEN))).await;
    match entries {
        Ok(Ok(e)) => axum::Json(e).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, format!("historique indisponible : {e}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// Libère le verrou « test en cours » quand le flux SSE se termine ou que la page se ferme.
struct BusyGuard(Shared);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::Release);
    }
}

async fn run_test(State(s): State<Shared>) -> Response {
    if s.busy.swap(true, Ordering::AcqRel) {
        return (StatusCode::CONFLICT, "un test est déjà en cours").into_response();
    }
    let guard = BusyGuard(s.clone());
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(bwip_core::run(s.options.clone(), tx));
    let (save, private) = (s.save, s.config.privacy);
    // Le test est enregistré avant que `done` parte : la page relit l'historique juste après.
    let stream = UnboundedReceiverStream::new(rx).then(move |e| async move {
        if let (true, Event::Done { report }) = (save, &e) {
            let report = (**report).clone();
            match tokio::task::spawn_blocking(move || History::open_default().and_then(|h| h.save(&report, private))).await {
                Ok(Ok(_)) => {}
                Ok(Err(err)) => eprintln!("historique non enregistré : {err}"),
                Err(err) => eprintln!("historique non enregistré : {err}"),
            }
        }
        Ok::<_, Infallible>(SseEvent::default().data(serde_json::to_string(&e).unwrap_or_default()))
    });
    // Tant que le flux vit, le verrou est pris ; s'il meurt (page fermée), le test est arrêté.
    let alive = (guard, AbortOnDrop(task.abort_handle()));
    let stream = stream.map(move |e| {
        let _alive = &alive;
        e
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10))).into_response()
}

struct AbortOnDrop(tokio::task::AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let cmd = ("open", vec![url]);
    #[cfg(windows)]
    let cmd = ("cmd", vec!["/C", "start", "", url]);
    #[cfg(not(any(target_os = "macos", windows)))]
    let cmd = ("xdg-open", vec![url]);
    if std::process::Command::new(cmd.0)
        .args(&cmd.1)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_err()
    {
        eprintln!("ouvre {url} dans ton navigateur");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, v.parse().unwrap());
        }
        h
    }

    #[test]
    fn local_page_is_allowed() {
        assert!(allowed(&headers(&[("host", "127.0.0.1:7878"), ("sec-fetch-site", "same-origin")]), 7878));
        assert!(allowed(&headers(&[("host", "localhost:7878"), ("origin", "http://localhost:7878")]), 7878));
    }

    #[test]
    fn api_requires_matching_token() {
        let req = |uri: &str| Request::builder().uri(uri).body(axum::body::Body::empty()).unwrap();
        assert!(has_token(&req("/api/run?t=abc"), "abc"));
        assert!(!has_token(&req("/api/run?t=abd"), "abc"));
        assert!(!has_token(&req("/api/run"), "abc"));
        let mut r = req("/api/history");
        r.headers_mut().insert("x-bwip-token", "abc".parse().unwrap());
        assert!(has_token(&r, "abc"));
    }

    #[test]
    fn tokens_are_long_and_distinct() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }

    #[test]
    fn rebinding_and_cross_site_are_refused() {
        assert!(!allowed(&headers(&[("host", "evil.example:7878")]), 7878));
        assert!(!allowed(&headers(&[("host", "127.0.0.1:7878"), ("sec-fetch-site", "cross-site")]), 7878));
        assert!(!allowed(&headers(&[("host", "127.0.0.1:7878"), ("origin", "https://evil.example")]), 7878));
        assert!(!allowed(&headers(&[("host", "127.0.0.1:9999")]), 7878));
    }
}

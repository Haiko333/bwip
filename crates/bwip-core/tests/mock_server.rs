//! Test complet contre un faux speed.cloudflare.com local : aucune requête vers Internet.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use bwip_core::{Event, Options, Phase};

#[derive(Default)]
struct Mock {
    rate_limited: bool,
    /// Requêtes de débit reçues (téléchargement), pour vérifier l'arrêt des flux.
    downloads: AtomicUsize,
}

async fn down(State(m): State<Arc<Mock>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let bytes: usize = q.get("bytes").and_then(|b| b.parse().ok()).unwrap_or(0);
    if bytes > 0 {
        m.downloads.fetch_add(1, Ordering::Relaxed);
    }
    if m.rate_limited && bytes > 0 {
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "120")], "").into_response();
    }
    // Ligne simulée d'environ 60 Mo/s : réponses plafonnées à 1 Mo après 100 ms.
    if bytes > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    ([("server-timing", "cfSpeedEdge;dur=1, cfSpeedWorker;dur=1")], vec![0u8; bytes.min(1_000_000)]).into_response()
}

async fn up(_body: Bytes) -> impl IntoResponse {
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    StatusCode::OK
}

async fn start(mock: Mock) -> String {
    start_shared(Arc::new(mock)).await
}

async fn start_shared(mock: Arc<Mock>) -> String {
    let meta = serde_json::json!({
        "clientIp": "203.0.113.7",
        "asn": 64500,
        "asOrganization": "FAI de test",
        "colo": {"iata": "TST", "city": "Testville"}
    });
    let app = Router::new()
        .route("/meta", get(move || async move { axum::Json(meta.clone()) }))
        .route("/cdn-cgi/trace", get(|| async { "tls=TLSv1.3\nhttp=http/1.1\nwarp=off\n" }))
        .route("/__down", get(down))
        .route("/__up", post(up))
        .with_state(mock);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn options(base: String) -> Options {
    Options { base, seconds: 1.5, max_bytes: 1_000_000_000, diagnostics: false, ..Options::default() }
}

async fn run(mock: Mock) -> (bwip_core::Report, Vec<Event>) {
    let base = start(mock).await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(bwip_core::run(options(base), tx));
    let mut events = Vec::new();
    while let Some(e) = rx.recv().await {
        events.push(e);
    }
    (task.await.unwrap().expect("rapport"), events)
}

#[tokio::test(flavor = "multi_thread")]
async fn full_run_measures_both_directions_and_latency() {
    let (report, events) = run(Mock::default()).await;

    assert_eq!(report.connection.isp.as_deref(), Some("FAI de test"));
    assert_eq!(report.connection.colo.as_deref(), Some("TST"));
    assert_eq!(report.connection.tls.as_deref(), Some("1.3"));
    let down = report.download.as_ref().expect("téléchargement mesuré");
    let up = report.upload.as_ref().expect("envoi mesuré");
    assert!(down.mbps > 0.0 && up.mbps > 0.0);
    assert!(down.seconds >= 1.4, "la durée arrête la mesure : {}", down.seconds);
    assert_eq!(report.latency.idle.expect("latence au repos").count, 20);
    assert!(report.latency.grade.is_some());
    assert!(!report.verdict.title.is_empty());

    let phases: Vec<Phase> = events
        .iter()
        .filter_map(|e| match e {
            Event::Phase { phase } => Some(*phase),
            _ => None,
        })
        .collect();
    assert_eq!(phases, vec![Phase::Meta, Phase::Dns, Phase::Idle, Phase::Download, Phase::Upload]);
    assert!(matches!(events.last(), Some(Event::Done { .. })));
    let measured = [Phase::Download, Phase::Upload];
    assert!(!report.skipped.iter().any(|s| measured.contains(&s.phase)), "{:?}", report.skipped);
}

#[tokio::test(flavor = "multi_thread")]
async fn too_short_load_explains_missing_grade() {
    let base = start(Mock::default()).await;
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let opts = Options { base, seconds: 1.5, max_bytes: 1, diagnostics: false, ..Options::default() };
    let report = bwip_core::run(opts, tx).await.unwrap();
    assert!(report.latency.grade.is_none());
    assert!(report.latency.note.as_deref().is_some_and(|n| n.contains("--max-mb")), "{:?}", report.latency.note);
    assert!(report.download.is_some(), "le débit reste affiché");
}

#[tokio::test(flavor = "multi_thread")]
async fn rate_limit_is_reported_with_wait_time() {
    let (report, _) = run(Mock { rate_limited: true, ..Mock::default() }).await;
    assert!(report.download.is_none());
    let skipped = report.skipped.iter().find(|s| s.phase == Phase::Download).expect("téléchargement signalé");
    assert!(skipped.reason.contains("réessaie dans 2 min"), "{}", skipped.reason);
    assert_eq!(report.verdict.title, "Test incomplet");
    assert!(report.verdict.detail.contains("Cloudflare limite"));
    assert!(report.upload.is_some(), "l'envoi reste mesuré");
}

#[tokio::test(flavor = "multi_thread")]
async fn abandoned_test_stops_all_streams() {
    let mock = Arc::new(Mock::default());
    let base = start_shared(mock.clone()).await;
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let opts = Options { base, seconds: 30.0, max_bytes: u64::MAX, diagnostics: false, ..Options::default() };
    let task = tokio::spawn(bwip_core::run(opts, tx));
    // En plein téléchargement (après ~1 s de latence au repos), on abandonne : page fermée, touche R.
    tokio::time::sleep(Duration::from_millis(1800)).await;
    assert!(mock.downloads.load(Ordering::Relaxed) > 0, "le téléchargement avait commencé");
    task.abort();
    drop(rx);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let after_abort = mock.downloads.load(Ordering::Relaxed);
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(mock.downloads.load(Ordering::Relaxed), after_abort, "des flux orphelins téléchargent encore");
}

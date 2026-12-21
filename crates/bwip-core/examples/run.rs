//! Test réel, événements en JSON : `cargo run -p bwip-core --example run`
#[tokio::main]
async fn main() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(bwip_core::run(bwip_core::Options::default(), tx));
    let mut throughput_events = 0;
    while let Some(e) = rx.recv().await {
        match &e {
            bwip_core::Event::Throughput { .. } => throughput_events += 1,
            bwip_core::Event::Done { report } => {
                let mut r = (**report).clone();
                r.latency.timeline.clear();
                if let Some(d) = r.download.as_mut() {
                    d.samples.truncate(3);
                }
                if let Some(u) = r.upload.as_mut() {
                    u.samples.truncate(3);
                }
                println!("{}", serde_json::to_string_pretty(&r).unwrap());
            }
            other => println!("{}", serde_json::to_string(other).unwrap()),
        }
    }
    println!("échantillons de débit : {throughput_events}");
    let _ = task.await;
}

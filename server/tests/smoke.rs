//! End-to-end smoke test: spawn the server binary on isolated ports, connect over
//! WebSocket, and assert it streams a `conservation: true` Metrics frame.

use std::process::Command;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::time::{timeout, Instant};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn server_streams_conservation_metrics_over_ws() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_server"))
        .env("PORT", "18080")
        .env("GATEWAY_PORT", "19001")
        .spawn()
        .expect("spawn server binary");

    let ok = run_check().await;
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        ok,
        "expected a Metrics frame with conservation:true within the deadline"
    );
}

async fn run_check() -> bool {
    // Retry the connect while the server binds its ports.
    let mut ws = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if let Ok((s, _)) = connect_async("ws://127.0.0.1:18080/ws").await {
            ws = Some(s);
            break;
        }
    }
    let Some(mut ws) = ws else { return false };

    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        match timeout(Duration::from_secs(1), ws.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => {
                let s = t.as_str();
                if s.contains("\"type\":\"Metrics\"") && s.contains("\"conservation\":true") {
                    return true;
                }
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(_))) | Ok(None) => return false,
            Err(_) => {} // per-recv timeout; keep going until the overall deadline
        }
    }
    false
}

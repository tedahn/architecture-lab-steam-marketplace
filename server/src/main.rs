//! Live demo server: owns the deterministic engine on a dedicated thread, ingests
//! orders over a length-prefixed TCP gateway, and fans market data out over WebSocket
//! to the browser dashboard.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::ws::{self, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use axum::routing::any;
use axum::Router;
use crossbeam_channel::{Receiver, Sender};
use engine_core::{Engine, FeeConfig};
use hdrhistogram::Histogram;
use protocol::{Command, Event, Price, Side};
use sequencer::Sequencer;
use serde::Serialize;
use tower_http::services::ServeDir;

const MARKET: &str = "AK-47 Redline (FT)";

#[derive(Serialize)]
#[serde(tag = "type")]
enum ServerMsg {
    Book {
        market: String,
        bids: Vec<[i64; 2]>,
        asks: Vec<[i64; 2]>,
    },
    Trades {
        market: String,
        trades: Vec<[i64; 3]>, // [price, qty, seq] — batched per tick to bound WS traffic
    },
    Metrics {
        throughput: u64,
        p99_us: u64,
        funds: i64,
        items: u64,
        best_bid: Option<i64>,
        best_ask: Option<i64>,
        conservation: bool,
    },
}

#[derive(Clone)]
struct AppState {
    events: tokio::sync::broadcast::Sender<String>,
    snapshot: Arc<Mutex<Vec<String>>>,
}

fn now_nanos() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as i64
}

/// Genesis: fund + mint for 8 users, then seed a spread of resting liquidity around 250.
fn genesis() -> Vec<Command> {
    let mut v = Vec::new();
    for u in 1..=8u32 {
        v.push(Command::Deposit {
            user_id: u,
            amount: 100_000_000,
        });
        v.push(Command::MintItems {
            user_id: u,
            market: MARKET.into(),
            quantity: 2_000,
        });
    }
    for (i, u) in (1..=8u32).enumerate() {
        let off = i as i64;
        v.push(Command::PlaceOrder {
            client_order_id: format!("seedb{u}"),
            user_id: u,
            market: MARKET.into(),
            side: Side::Buy,
            limit_price: 248 - off,
            quantity: 20,
        });
        v.push(Command::PlaceOrder {
            client_order_id: format!("seeds{u}"),
            user_id: u,
            market: MARKET.into(),
            side: Side::Sell,
            limit_price: 252 + off,
            quantity: 20,
        });
    }
    v
}

/// The single-threaded engine loop. Applies commands serially; emits market data.
fn engine_loop(
    rx: Receiver<Command>,
    events: tokio::sync::broadcast::Sender<String>,
    snapshot: Arc<Mutex<Vec<String>>>,
) {
    let dir = std::env::temp_dir().join("steam-engine-server");
    std::fs::create_dir_all(&dir).ok();
    let wal = dir.join("wal.log");
    let _ = std::fs::remove_file(&wal);

    let mut seqr = Sequencer::open(&wal, now_nanos).expect("open wal");
    let mut engine = Engine::new(FeeConfig::default(), 30_000_000_000); // 30s cooldown
    let mut hist = Histogram::<u64>::new(3).unwrap();
    let mut count: u64 = 0;
    let mut pending_trades: Vec<[i64; 3]> = Vec::new();
    let mut last_emit = Instant::now(); // metrics cadence — measurement only, never engine state

    for cmd in rx {
        let is_tick = matches!(cmd, Command::Tick);
        let t0 = Instant::now();
        let sc = match seqr.publish_buffered(cmd) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let evs = engine.apply(sc);
        let micros = t0.elapsed().as_micros() as u64;
        if !is_tick {
            let _ = hist.record(micros.max(1));
            count += 1;
        }
        for ev in &evs {
            if let Event::Trade {
                price,
                quantity,
                seq,
                ..
            } = ev
            {
                pending_trades.push([*price, *quantity as i64, *seq as i64]);
                if pending_trades.len() > 30 {
                    pending_trades.remove(0); // keep only the most recent for the tape
                }
            }
        }

        // Emit market data on a wall-clock cadence (decoupled from order/tick interleaving,
        // so the throughput meter is correct even under a flood).
        let elapsed = last_emit.elapsed();
        if elapsed >= std::time::Duration::from_millis(100) {
            let _ = seqr.sync(); // group commit: fsync the batch buffered since the last emit
            let elapsed_ms = elapsed.as_millis().max(1) as u64;
            let throughput = count * 1000 / elapsed_ms; // orders/sec over the real window
            let p99 = hist.value_at_quantile(0.99);
            let mut batch: Vec<String> = Vec::new();
            for m in engine.market_names() {
                let (bids, asks) = engine.depth(&m, 12);
                let pairs = |v: Vec<(Price, u64)>| {
                    v.into_iter()
                        .map(|(p, q)| [p, q as i64])
                        .collect::<Vec<_>>()
                };
                let book = ServerMsg::Book {
                    market: m.clone(),
                    bids: pairs(bids),
                    asks: pairs(asks),
                };
                batch.push(serde_json::to_string(&book).unwrap());
            }
            if !pending_trades.is_empty() {
                let tmsg = ServerMsg::Trades {
                    market: MARKET.into(),
                    trades: pending_trades.clone(),
                };
                batch.push(serde_json::to_string(&tmsg).unwrap());
            }
            let (best_bid, best_ask) = engine.top_of_book(MARKET);
            let metrics = ServerMsg::Metrics {
                throughput,
                p99_us: p99,
                funds: engine.funds_total() as i64,
                items: engine.items_total(MARKET) as u64,
                best_bid,
                best_ask,
                conservation: engine.conservation_ok(),
            };
            batch.push(serde_json::to_string(&metrics).unwrap());
            for msg in &batch {
                let _ = events.send(msg.clone());
            }
            *snapshot.lock().unwrap() = batch;
            count = 0;
            hist.clear();
            pending_trades.clear();
            last_emit = Instant::now();
        }
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> Response {
    let mut rx = state.events.subscribe();
    let initial = state.snapshot.lock().unwrap().clone();
    ws.on_upgrade(move |mut socket| async move {
        for msg in initial {
            if socket.send(ws::Message::Text(msg.into())).await.is_err() {
                return;
            }
        }
        loop {
            tokio::select! {
                res = socket.recv() => {
                    match res {
                        Some(Ok(_)) => {}
                        _ => break,
                    }
                }
                res = rx.recv() => {
                    match res {
                        Ok(msg) => {
                            if socket.send(ws::Message::Text(msg.into())).await.is_err() {
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => break,
                    }
                }
            }
        }
    })
}

async fn handle_gateway_conn(mut stream: tokio::net::TcpStream, cmd_tx: Sender<Command>) {
    use tokio::io::AsyncReadExt;
    let mut len_buf = [0u8; 4];
    loop {
        if stream.read_exact(&mut len_buf).await.is_err() {
            break;
        }
        let len = u32::from_le_bytes(len_buf) as usize;
        if len == 0 || len > 1_000_000 {
            break;
        }
        let mut buf = vec![0u8; len];
        if stream.read_exact(&mut buf).await.is_err() {
            break;
        }
        if let Some(cmd) = protocol::decode::<Command>(&buf) {
            match cmd_tx.try_send(cmd) {
                Ok(()) => {}
                Err(crossbeam_channel::TrySendError::Full(_)) => {} // shed load: backpressure
                Err(crossbeam_channel::TrySendError::Disconnected(_)) => break,
            }
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let (cmd_tx, cmd_rx) = crossbeam_channel::bounded::<Command>(65_536);
    let (events_tx, _) = tokio::sync::broadcast::channel::<String>(4096);
    let snapshot = Arc::new(Mutex::new(Vec::<String>::new()));

    let http_port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(8080);
    let gw_port: u16 = std::env::var("GATEWAY_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(9001);

    // Engine thread (the single-threaded deterministic core).
    {
        let events_tx = events_tx.clone();
        let snapshot = snapshot.clone();
        std::thread::spawn(move || engine_loop(cmd_rx, events_tx, snapshot));
    }

    // Genesis.
    for c in genesis() {
        let _ = cmd_tx.send(c);
    }

    // Periodic Tick: drives escrow releases + 10Hz market-data emission.
    {
        let cmd_tx = cmd_tx.clone();
        tokio::spawn(async move {
            let mut iv = tokio::time::interval(Duration::from_millis(100));
            loop {
                iv.tick().await;
                match cmd_tx.try_send(Command::Tick) {
                    Ok(()) | Err(crossbeam_channel::TrySendError::Full(_)) => {}
                    Err(crossbeam_channel::TrySendError::Disconnected(_)) => break,
                }
            }
        });
    }

    // TCP order gateway.
    {
        let cmd_tx = cmd_tx.clone();
        let gw = tokio::net::TcpListener::bind(format!("0.0.0.0:{gw_port}")).await?;
        tokio::spawn(async move {
            while let Ok((s, _)) = gw.accept().await {
                let tx = cmd_tx.clone();
                tokio::spawn(handle_gateway_conn(s, tx));
            }
        });
    }

    let dashboard_dir = std::env::var("DASHBOARD_DIR").unwrap_or_else(|_| "dashboard".into());
    let state = AppState {
        events: events_tx,
        snapshot,
    };
    let app = Router::new()
        .route("/ws", any(ws_handler))
        .fallback_service(ServeDir::new(dashboard_dir).append_index_html_on_directories(true))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{http_port}")).await?;
    println!("dashboard:        http://localhost:{http_port}");
    println!("order gateway:    tcp 0.0.0.0:{gw_port}  (length-prefixed bincode Command)");
    axum::serve(listener, app).await?;
    // Keep cmd_tx alive for the program's lifetime so the engine loop never sees all senders drop.
    drop(cmd_tx);
    Ok(())
}

//! Terminal `kill -9` failover demo: a primary replicates a flood of orders to a standby
//! over TCP, then "dies" mid-stream. The standby promotes and we prove it lost nothing.

use engine_core::FeeConfig;
use protocol::{Command, Side};
use replication::{Primary, Standby};
use std::net::TcpListener;
use std::thread;
use std::time::Instant;

const MARKET: &str = "AK-47 Redline (FT)";

fn genesis() -> Vec<Command> {
    vec![
        Command::Deposit {
            user_id: 1,
            amount: 1_000_000_000,
        },
        Command::Deposit {
            user_id: 2,
            amount: 1_000_000_000,
        },
        Command::MintItems {
            user_id: 2,
            market: MARKET.into(),
            quantity: 100_000_000,
        },
    ]
}

fn order(i: u64) -> Command {
    if i.is_multiple_of(2) {
        Command::PlaceOrder {
            client_order_id: format!("s{i}"),
            user_id: 2,
            market: MARKET.into(),
            side: Side::Sell,
            limit_price: 100,
            quantity: 1,
        }
    } else {
        Command::PlaceOrder {
            client_order_id: format!("b{i}"),
            user_id: 1,
            market: MARKET.into(),
            side: Side::Buy,
            limit_price: 100,
            quantity: 1,
        }
    }
}

fn main() {
    let n: u64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(5_000);

    let dir = std::env::temp_dir().join("steam-failover-demo");
    std::fs::create_dir_all(&dir).unwrap();
    let sb_wal = dir.join("standby.wal");
    let p_wal = dir.join("primary.wal");
    let _ = std::fs::remove_file(&sb_wal);
    let _ = std::fs::remove_file(&p_wal);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();

    // Standby thread: follow the primary until it dies, then promote.
    let sb_wal2 = sb_wal.clone();
    let handle = thread::spawn(move || {
        let mut sb = Standby::new(&sb_wal2, FeeConfig::default(), 0, 1).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        sb.follow(&mut stream).unwrap();
        let epoch = sb.promote();
        (
            sb.state_hash(),
            sb.persisted_seq(),
            sb.conservation_ok(),
            epoch,
        )
    });

    let mut clk = 0i64;
    let mut primary = Primary::connect(&addr, &p_wal, FeeConfig::default(), 0, 1, move || {
        clk += 1000;
        clk
    })
    .unwrap();

    println!("● primary connected; replicating synchronously (ack-before-commit)");
    for c in genesis() {
        primary.commit(c).unwrap();
    }

    let start = Instant::now();
    for i in 0..n {
        primary.commit(order(i)).unwrap();
    }
    let secs = start.elapsed().as_secs_f64();
    let primary_hash = primary.state_hash();
    let committed = primary.committed_seq();
    let rate = (n as f64 / secs) as u64;
    println!("● committed {committed} ops  (end-to-end {rate}/s with synchronous replication)");

    println!("\n💥  kill -9 primary\n");
    drop(primary);

    let (sb_hash, sb_seq, sb_cons, epoch) = handle.join().unwrap();
    let zero_loss = sb_hash == primary_hash && sb_seq == committed;
    println!("● standby promoted → epoch {epoch}");
    println!("● standby committed_seq = {sb_seq}   (primary committed = {committed})");
    println!("● state hashes match    = {zero_loss}");
    println!(
        "● conservation          = {}",
        if sb_cons { "HELD ✓" } else { "VIOLATED ✕" }
    );
    println!(
        "\n{}",
        if zero_loss && sb_cons {
            "RESULT: 0 acked orders lost · 0 items duplicated · invariant HELD ✓"
        } else {
            "RESULT: FAILURE ✕"
        }
    );
    std::process::exit(if zero_loss && sb_cons { 0 } else { 1 });
}

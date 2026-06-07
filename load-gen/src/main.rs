//! Synthetic load generator: floods the order gateway with random PlaceOrder commands
//! and reports the achieved send rate. The engine processes serially, so TCP backpressure
//! caps this to the engine's sustained throughput.

use protocol::{encode, Command, Side};
use std::io::{BufWriter, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const MARKET: &str = "AK-47 Redline (FT)";

fn main() {
    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:9001".into());

    // Retry connect so `docker compose up` ordering doesn't matter.
    let stream = loop {
        match TcpStream::connect(&addr) {
            Ok(s) => break s,
            Err(_) => {
                eprintln!("waiting for gateway at {addr} ...");
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    };
    stream.set_nodelay(true).ok();
    let mut out = BufWriter::with_capacity(1 << 16, stream);

    let mut rng: u64 = 0x9E3779B97F4A7C15;
    let mut next: u64 = 0;
    let mut window: u64 = 0;
    let mut total: u64 = 0;
    let mut tick = Instant::now();
    println!("flooding {addr} with orders for {MARKET:?} — Ctrl-C to stop");

    loop {
        // xorshift64 PRNG (no deps)
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;

        let user = (rng % 8) as u32 + 1;
        let side = if (rng >> 3) & 1 == 0 {
            Side::Buy
        } else {
            Side::Sell
        };
        // Simple market model around mid 250: ~40% aggressive (marketable) flow crosses the
        // spread and trades; the rest is passive limit liquidity that builds two-sided depth.
        let aggressive = (rng >> 4) % 5 < 2;
        let price = match (side, aggressive) {
            (Side::Buy, false) => 249 - ((rng >> 6) % 5) as i64, // passive bid  245..=249
            (Side::Buy, true) => 250 + ((rng >> 6) % 3) as i64,  // lift offers  250..=252
            (Side::Sell, false) => 251 + ((rng >> 6) % 5) as i64, // passive ask 251..=255
            (Side::Sell, true) => 250 - ((rng >> 6) % 3) as i64, // hit bids    248..=250
        };
        let qty = 1 + (rng >> 11) % 5;
        next += 1;
        let cmd = Command::PlaceOrder {
            client_order_id: format!("lg{next}"),
            user_id: user,
            market: MARKET.into(),
            side,
            limit_price: price,
            quantity: qty,
        };

        let payload = encode(&cmd);
        if out
            .write_all(&(payload.len() as u32).to_le_bytes())
            .is_err()
        {
            break;
        }
        if out.write_all(&payload).is_err() {
            break;
        }
        window += 1;
        total += 1;
        if total.is_multiple_of(1024) && out.flush().is_err() {
            break;
        }
        if tick.elapsed() >= Duration::from_secs(1) {
            let _ = out.flush();
            println!("sent {window} orders/s   (total {total})");
            window = 0;
            tick = Instant::now();
        }
    }
}

mod scenario;

use engine_core::{Engine, FeeConfig};
use sequencer::Sequencer;
use std::cell::Cell;

fn main() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join("steam-engine-demo");
    std::fs::create_dir_all(&dir)?;
    let wal = dir.join("wal.log");
    let _ = std::fs::remove_file(&wal);

    // Deterministic logical clock for the demo: +1000ns per command.
    let tick = Cell::new(0i64);
    let mut seqr = Sequencer::open(&wal, move || {
        let t = tick.get() + 1_000;
        tick.set(t);
        t
    })?;
    let mut engine = Engine::new(FeeConfig::default(), 5_000);

    for command in scenario::sample() {
        let sc = seqr.publish(command)?; // durable BEFORE apply
        for ev in engine.apply(sc) {
            println!("{ev:?}");
        }
    }
    println!("conservation_ok = {}", engine.conservation_ok());
    println!("state_hash    = {}", hex(&engine.state_hash()));
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

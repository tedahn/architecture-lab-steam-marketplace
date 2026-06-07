use engine_core::{Engine, FeeConfig};
use sequencer::Sequencer;
use std::cell::Cell;

fn node_sample() -> Vec<protocol::Command> {
    use protocol::{Command, Side};
    vec![
        Command::Deposit {
            user_id: 1,
            amount: 1_000_000,
        },
        Command::Deposit {
            user_id: 2,
            amount: 1_000_000,
        },
        Command::MintItems {
            user_id: 2,
            market: "m".into(),
            quantity: 50,
        },
        Command::PlaceOrder {
            client_order_id: "s1".into(),
            user_id: 2,
            market: "m".into(),
            side: Side::Sell,
            limit_price: 250,
            quantity: 10,
        },
        Command::PlaceOrder {
            client_order_id: "b1".into(),
            user_id: 1,
            market: "m".into(),
            side: Side::Buy,
            limit_price: 260,
            quantity: 8,
        },
        Command::Tick,
    ]
}

#[test]
fn replaying_the_wal_reproduces_the_live_state_hash() {
    let dir = tempfile::tempdir().unwrap();
    let wal = dir.path().join("wal.log");

    // live run
    let tick = Cell::new(0i64);
    let mut seqr = Sequencer::open(&wal, move || {
        let t = tick.get() + 1_000;
        tick.set(t);
        t
    })
    .unwrap();
    let mut live = Engine::new(FeeConfig::default(), 5_000);
    for command in node_sample() {
        let sc = seqr.publish(command).unwrap();
        live.apply(sc);
    }
    let live_hash = live.state_hash();

    // cold replay from the durable WAL
    let mut replayed = Engine::new(FeeConfig::default(), 5_000);
    for sc in Sequencer::recover(&wal).unwrap() {
        replayed.apply(sc);
    }
    assert_eq!(
        live_hash,
        replayed.state_hash(),
        "replay diverged from live"
    );
}

//! Failover correctness: zero acked-order loss, idempotent retry after promotion,
//! and epoch fencing of a stale primary.

use engine_core::FeeConfig;
use protocol::{Command, Seq, SeqCommand, Side};
use replication::{Primary, Standby};
use std::net::TcpListener;
use std::thread;

const MARKET: &str = "m";
// Long enough that escrow never releases during a test, so a duplicate retry is a true no-op.
const COOLDOWN: i64 = 1_000_000_000_000;

fn genesis() -> Vec<Command> {
    vec![
        Command::Deposit {
            user_id: 1,
            amount: 100_000_000,
        },
        Command::Deposit {
            user_id: 2,
            amount: 100_000_000,
        },
        Command::MintItems {
            user_id: 2,
            market: MARKET.into(),
            quantity: 1_000_000,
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

/// Run a primary→standby flood of `n` orders, kill the primary, and return the promoted
/// standby plus the primary's pre-death state hash and committed seq.
fn run_failover(n: u64) -> (Standby, [u8; 32], Seq) {
    let dir = tempfile::tempdir().unwrap();
    let sb_wal = dir.path().join("standby.wal");
    let p_wal = dir.path().join("primary.wal");

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();

    let handle = thread::spawn(move || {
        let mut sb = Standby::new(&sb_wal, FeeConfig::default(), COOLDOWN, 1).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        sb.follow(&mut stream).unwrap();
        sb.promote();
        sb
    });

    let mut clk = 0i64;
    let mut primary = Primary::connect(
        &addr,
        &p_wal,
        FeeConfig::default(),
        COOLDOWN,
        1,
        move || {
            clk += 1000;
            clk
        },
    )
    .unwrap();
    for c in genesis() {
        primary.commit(c).unwrap();
    }
    for i in 0..n {
        primary.commit(order(i)).unwrap();
    }
    let primary_hash = primary.state_hash();
    let committed = primary.committed_seq();
    assert!(primary.conservation_ok());

    drop(primary); // "kill -9"

    let sb = handle.join().unwrap();
    (sb, primary_hash, committed)
}

#[test]
fn primary_dies_standby_promotes_with_zero_acked_loss() {
    let (sb, primary_hash, committed) = run_failover(500);
    assert_eq!(sb.epoch(), 2, "standby should promote and bump epoch");
    assert_eq!(
        sb.persisted_seq(),
        committed,
        "standby holds every committed seq"
    );
    assert_eq!(
        sb.state_hash(),
        primary_hash,
        "standby state identical to primary — zero loss"
    );
    assert!(sb.conservation_ok(), "conservation holds across failover");
}

#[test]
fn retry_after_failover_is_idempotent() {
    let (mut sb, _hash, committed) = run_failover(50);
    let before = sb.state_hash();
    // "b1" (order i=1) was a committed buy from user 1 — retry it on the promoted node.
    let retry = SeqCommand {
        seq: committed + 1,
        ts: (committed + 1) as i64 * 1000,
        command: Command::PlaceOrder {
            client_order_id: "b1".into(),
            user_id: 1,
            market: MARKET.into(),
            side: Side::Buy,
            limit_price: 100,
            quantity: 1,
        },
    };
    let evs = sb.apply(retry).unwrap();
    let is_dup = evs
        .iter()
        .any(|e| matches!(e, protocol::Event::Duplicate { .. }));
    assert!(
        is_dup,
        "duplicate client_order_id must be rejected after failover"
    );
    assert_eq!(sb.state_hash(), before, "duplicate must not mutate state");
}

#[test]
fn stale_primary_is_fenced_by_epoch() {
    let dir = tempfile::tempdir().unwrap();
    let sb_wal = dir.path().join("standby.wal");
    let p_wal = dir.path().join("primary.wal");

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();

    // Standby already at epoch 5 (e.g. after prior promotions).
    let handle = thread::spawn(move || {
        let mut sb = Standby::new(&sb_wal, FeeConfig::default(), 0, 5).unwrap();
        let before = sb.state_hash();
        let (mut stream, _) = listener.accept().unwrap();
        sb.follow(&mut stream).unwrap();
        (sb.persisted_seq(), sb.state_hash() == before)
    });

    // A stale primary at epoch 3 tries to push a record.
    let mut clk = 0i64;
    let mut stale = Primary::connect(&addr, &p_wal, FeeConfig::default(), 0, 3, move || {
        clk += 1000;
        clk
    })
    .unwrap();
    let _ = stale.commit(Command::Deposit {
        user_id: 1,
        amount: 100,
    }); // fenced → ack never comes
    drop(stale);

    let (persisted, unchanged) = handle.join().unwrap();
    assert_eq!(
        persisted, 0,
        "fenced: stale primary's record is not applied"
    );
    assert!(unchanged, "fenced: standby state unchanged");
}

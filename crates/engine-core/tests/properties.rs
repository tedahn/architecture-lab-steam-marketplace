use engine_core::{Engine, FeeConfig};
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use protocol::*;

fn arb_command(seq: Seq) -> impl Strategy<Value = Command> {
    prop_oneof![
        (1u32..4, 1i64..200, 1u64..6).prop_map(move |(u, p, q)| Command::PlaceOrder {
            client_order_id: format!("c{seq}"),
            user_id: u,
            market: "m".into(),
            side: if seq.is_multiple_of(2) {
                Side::Buy
            } else {
                Side::Sell
            },
            limit_price: p,
            quantity: q,
        }),
        (1u32..4, 1u64..seq.max(2)).prop_map(|(u, oid)| Command::Cancel {
            user_id: u,
            order_id: oid
        }),
        Just(Command::Tick),
    ]
}

proptest! {
    #[test]
    fn conservation_holds_under_random_sequences(n in 1usize..120) {
        let mut e = Engine::new(FeeConfig::default(), 100);
        let mut seq = 0u64;
        for u in 1..4u32 {
            seq += 1;
            e.apply(SeqCommand { seq, ts: 0, command: Command::Deposit { user_id: u, amount: 1_000_000 } });
            seq += 1;
            e.apply(SeqCommand { seq, ts: 0, command: Command::MintItems { user_id: u, market: "m".into(), quantity: 100 } });
        }
        let mut runner = proptest::test_runner::TestRunner::deterministic();
        let mut ts = 1i64;
        for _ in 0..n {
            seq += 1;
            ts += 10;
            let cmd = arb_command(seq).new_tree(&mut runner).unwrap().current();
            e.apply(SeqCommand { seq, ts, command: cmd });
            prop_assert!(e.conservation_ok(), "conservation broke at seq {seq}");
        }
    }

    #[test]
    fn duplicate_client_order_id_never_creates_two_orders(_n in 0usize..1) {
        let mut e = Engine::new(FeeConfig::default(), 0);
        e.apply(SeqCommand { seq: 1, ts: 0, command: Command::Deposit { user_id: 1, amount: 1_000 } });
        let mk = |seq| SeqCommand {
            seq,
            ts: 0,
            command: Command::PlaceOrder {
                client_order_id: "dup".into(),
                user_id: 1,
                market: "m".into(),
                side: Side::Buy,
                limit_price: 10,
                quantity: 1,
            },
        };
        let first = e.apply(mk(2));
        let second = e.apply(mk(3));
        // NB: extract booleans first — prop_assert! stringifies its condition and would
        // mis-parse the `{ .. }` braces in matches!() as a format string.
        let accepted = first.iter().any(|e| matches!(e, Event::OrderAccepted { .. }));
        let is_dup = second.iter().any(|e| matches!(e, Event::Duplicate { original_order_id: 2, .. }));
        prop_assert!(accepted);
        prop_assert!(is_dup);
        prop_assert_eq!(e.reserved(1), 10); // only ONE reservation
    }
}

use protocol::{Command, Side};

/// A deterministic sample command stream (commands only; the sequencer stamps seq+ts).
pub fn sample() -> Vec<Command> {
    let m = "AK-47 Redline (FT)";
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
            market: m.into(),
            quantity: 50,
        },
        Command::PlaceOrder {
            client_order_id: "s1".into(),
            user_id: 2,
            market: m.into(),
            side: Side::Sell,
            limit_price: 250,
            quantity: 10,
        },
        Command::PlaceOrder {
            client_order_id: "s2".into(),
            user_id: 2,
            market: m.into(),
            side: Side::Sell,
            limit_price: 255,
            quantity: 10,
        },
        Command::PlaceOrder {
            client_order_id: "b1".into(),
            user_id: 1,
            market: m.into(),
            side: Side::Buy,
            limit_price: 252,
            quantity: 6,
        },
        Command::PlaceOrder {
            client_order_id: "b2".into(),
            user_id: 1,
            market: m.into(),
            side: Side::Buy,
            limit_price: 260,
            quantity: 8,
        },
        Command::Tick,
    ]
}

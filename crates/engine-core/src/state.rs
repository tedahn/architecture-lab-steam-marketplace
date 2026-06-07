use crate::book::OrderBook;
use crate::engine::{Engine, FeeAccounts, ItemBalance, Wallet};
use protocol::{OrderId, Qty, Ts, UserId};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Deterministic, fully-ordered view of engine state for hashing/snapshotting.
/// The escrow heap is unordered, so it is sorted before hashing.
#[derive(Serialize)]
struct Canonical<'a> {
    wallets: &'a BTreeMap<UserId, Wallet>,
    items: &'a BTreeMap<(UserId, String), ItemBalance>,
    fees: &'a FeeAccounts,
    dedup: &'a BTreeMap<(UserId, String), OrderId>,
    markets: &'a BTreeMap<String, OrderBook>,
    escrow_sorted: Vec<(Ts, UserId, String, Qty)>,
}

impl Engine {
    pub fn state_hash(&self) -> [u8; 32] {
        let mut escrow_sorted: Vec<(Ts, UserId, String, Qty)> =
            self.escrow.iter().map(|r| r.0.clone()).collect();
        escrow_sorted.sort();
        let canon = Canonical {
            wallets: &self.wallets,
            items: &self.items,
            fees: &self.fees,
            dedup: &self.dedup,
            markets: &self.markets,
            escrow_sorted,
        };
        let bytes = bincode::serialize(&canon).expect("serialize canonical");
        let mut h = Sha256::new();
        h.update(&bytes);
        h.finalize().into()
    }
}

#[cfg(test)]
mod tests {
    use crate::{Engine, FeeConfig};
    use protocol::*;

    fn run(cmds: &[(Seq, Ts, Command)]) -> [u8; 32] {
        let mut e = Engine::new(FeeConfig::default(), 100);
        for (seq, ts, c) in cmds {
            e.apply(SeqCommand {
                seq: *seq,
                ts: *ts,
                command: c.clone(),
            });
        }
        e.state_hash()
    }

    #[test]
    fn same_stream_same_hash() {
        let cmds = vec![
            (
                1u64,
                0i64,
                Command::Deposit {
                    user_id: 1,
                    amount: 10_000,
                },
            ),
            (
                2,
                0,
                Command::MintItems {
                    user_id: 2,
                    market: "m".into(),
                    quantity: 9,
                },
            ),
            (
                3,
                1,
                Command::PlaceOrder {
                    client_order_id: "s".into(),
                    user_id: 2,
                    market: "m".into(),
                    side: Side::Sell,
                    limit_price: 100,
                    quantity: 5,
                },
            ),
            (
                4,
                2,
                Command::PlaceOrder {
                    client_order_id: "b".into(),
                    user_id: 1,
                    market: "m".into(),
                    side: Side::Buy,
                    limit_price: 100,
                    quantity: 3,
                },
            ),
            (5, 200, Command::Tick),
        ];
        assert_eq!(run(&cmds), run(&cmds)); // bit-identical across runs
    }
}

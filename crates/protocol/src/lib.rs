use serde::{Deserialize, Serialize};

pub type UserId = u32;
pub type OrderId = u64;
pub type Seq = u64;
pub type Price = i64; // minor units (e.g. cents)
pub type Qty = u64;
pub type Ts = i64; // logical time (nanoseconds), assigned by the sequencer

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    Deposit {
        user_id: UserId,
        amount: Price,
    },
    MintItems {
        user_id: UserId,
        market: String,
        quantity: Qty,
    },
    PlaceOrder {
        client_order_id: String,
        user_id: UserId,
        market: String,
        side: Side,
        limit_price: Price,
        quantity: Qty,
    },
    Cancel {
        user_id: UserId,
        order_id: OrderId,
    },
    Tick,
}

/// A command after the sequencer has stamped it. The ONLY source of time/order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeqCommand {
    pub seq: Seq,
    pub ts: Ts,
    pub command: Command,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RejectReason {
    InsufficientFunds,
    InsufficientItems,
    UnknownOrder,
    BadRequest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    OrderAccepted {
        seq: Seq,
        order_id: OrderId,
        user_id: UserId,
        market: String,
        side: Side,
        price: Price,
        quantity: Qty,
    },
    OrderRejected {
        seq: Seq,
        client_order_id: String,
        user_id: UserId,
        reason: RejectReason,
    },
    Trade {
        seq: Seq,
        market: String,
        maker_order: OrderId,
        taker_order: OrderId,
        price: Price,
        quantity: Qty,
    },
    OrderCanceled {
        seq: Seq,
        order_id: OrderId,
    },
    EscrowReleased {
        seq: Seq,
        user_id: UserId,
        market: String,
        quantity: Qty,
    },
    Duplicate {
        seq: Seq,
        client_order_id: String,
        original_order_id: OrderId,
    },
}

pub fn encode<T: Serialize>(value: &T) -> Vec<u8> {
    bincode::serialize(value).expect("bincode serialize")
}

pub fn decode<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Option<T> {
    bincode::deserialize(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seqcommand_round_trips() {
        let sc = SeqCommand {
            seq: 7,
            ts: 1_000,
            command: Command::PlaceOrder {
                client_order_id: "c1".into(),
                user_id: 42,
                market: "AK-47 Redline (FT)".into(),
                side: Side::Buy,
                limit_price: 250,
                quantity: 3,
            },
        };
        let bytes = encode(&sc);
        let back: SeqCommand = decode(&bytes).unwrap();
        assert_eq!(sc, back);
    }
}

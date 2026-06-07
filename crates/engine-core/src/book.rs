use protocol::{OrderId, Price, Qty, Side, UserId};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct RestingOrder {
    pub order_id: OrderId,
    pub user_id: UserId,
    pub remaining: Qty,
    pub limit_price: Price,
}

#[derive(Default, Clone, Debug, serde::Serialize)]
pub(crate) struct OrderBook {
    pub bids: BTreeMap<Price, VecDeque<RestingOrder>>,
    pub asks: BTreeMap<Price, VecDeque<RestingOrder>>,
}

impl OrderBook {
    pub fn rest(&mut self, side: Side, order: RestingOrder) {
        let level = match side {
            Side::Buy => self.bids.entry(order.limit_price).or_default(),
            Side::Sell => self.asks.entry(order.limit_price).or_default(),
        };
        level.push_back(order);
    }

    #[allow(dead_code)] // used by tests now; market-data publisher (Plan 2) will use it
    pub fn best_bid(&self) -> Option<Price> {
        self.bids.last_key_value().map(|(p, _)| *p)
    }

    #[allow(dead_code)] // used by tests now; market-data publisher (Plan 2) will use it
    pub fn best_ask(&self) -> Option<Price> {
        self.asks.first_key_value().map(|(p, _)| *p)
    }

    /// Remove a specific resting order; returns it. Prunes an emptied level.
    pub fn remove(&mut self, side: Side, price: Price, order_id: OrderId) -> Option<RestingOrder> {
        let book = match side {
            Side::Buy => &mut self.bids,
            Side::Sell => &mut self.asks,
        };
        let level = book.get_mut(&price)?;
        let idx = level.iter().position(|o| o.order_id == order_id)?;
        let removed = level.remove(idx);
        if level.is_empty() {
            book.remove(&price);
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ro(id: OrderId, user: UserId, qty: Qty, price: Price) -> RestingOrder {
        RestingOrder {
            order_id: id,
            user_id: user,
            remaining: qty,
            limit_price: price,
        }
    }

    #[test]
    fn best_bid_is_highest_best_ask_is_lowest() {
        let mut b = OrderBook::default();
        b.rest(Side::Buy, ro(1, 1, 5, 100));
        b.rest(Side::Buy, ro(2, 1, 5, 105));
        b.rest(Side::Sell, ro(3, 2, 5, 110));
        b.rest(Side::Sell, ro(4, 2, 5, 108));
        assert_eq!(b.best_bid(), Some(105));
        assert_eq!(b.best_ask(), Some(108));
    }

    #[test]
    fn remove_pulls_order_and_prunes_empty_level() {
        let mut b = OrderBook::default();
        b.rest(Side::Sell, ro(3, 2, 5, 110));
        let removed = b.remove(Side::Sell, 110, 3).unwrap();
        assert_eq!(removed.order_id, 3);
        assert_eq!(b.best_ask(), None);
    }
}

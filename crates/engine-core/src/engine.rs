use protocol::*;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use crate::book::{OrderBook, RestingOrder};

/// One side of an aggregated order-book depth view: `(price, total_qty)` per level.
pub type DepthSide = Vec<(Price, Qty)>;

#[derive(Clone, Copy, Debug)]
pub struct FeeConfig {
    pub steam_bps: i64,
    pub game_bps: i64,
}
impl Default for FeeConfig {
    fn default() -> Self {
        Self {
            steam_bps: 500,
            game_bps: 1000,
        } // ~5% + ~10%
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Wallet {
    pub available: i64,
    pub reserved: i64,
}

#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct ItemBalance {
    pub tradable: u64,
    pub listed: u64,
    pub held: u64,
}

#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) struct FeeAccounts {
    pub steam: i64,
    pub publisher: i64,
}

pub(crate) struct Fill {
    pub maker_order: OrderId,
    pub maker_user: UserId,
    pub exec_price: Price,
    pub qty: Qty,
}

pub struct Engine {
    pub(crate) markets: BTreeMap<String, OrderBook>,
    pub(crate) wallets: BTreeMap<UserId, Wallet>,
    pub(crate) items: BTreeMap<(UserId, String), ItemBalance>,
    pub(crate) fees: FeeAccounts,
    pub(crate) dedup: BTreeMap<(UserId, String), OrderId>,
    pub(crate) order_loc: BTreeMap<OrderId, (String, Side, Price)>,
    // min-heap on release_ts via Reverse; tuple gives deterministic tie-break order.
    pub(crate) escrow: BinaryHeap<Reverse<(Ts, UserId, String, Qty)>>,
    fee_cfg: FeeConfig,
    cooldown_ns: i64,
    funds_baseline: i128,
    items_baseline: BTreeMap<String, u128>,
}

impl Engine {
    pub fn new(fee_cfg: FeeConfig, cooldown_ns: i64) -> Self {
        Self {
            markets: BTreeMap::new(),
            wallets: BTreeMap::new(),
            items: BTreeMap::new(),
            fees: FeeAccounts::default(),
            dedup: BTreeMap::new(),
            order_loc: BTreeMap::new(),
            escrow: BinaryHeap::new(),
            fee_cfg,
            cooldown_ns,
            funds_baseline: 0,
            items_baseline: BTreeMap::new(),
        }
    }

    pub fn apply(&mut self, sc: SeqCommand) -> Vec<Event> {
        let mut events = Vec::new();
        self.drain_escrow(sc.ts, sc.seq, &mut events);
        match sc.command {
            Command::Tick => {}
            Command::Deposit { user_id, amount } => {
                self.wallets.entry(user_id).or_default().available += amount;
                self.funds_baseline += amount as i128;
            }
            Command::MintItems {
                user_id,
                market,
                quantity,
            } => {
                self.items
                    .entry((user_id, market.clone()))
                    .or_default()
                    .tradable += quantity;
                *self.items_baseline.entry(market).or_default() += quantity as u128;
            }
            Command::Cancel { user_id, order_id } => {
                self.cancel(user_id, order_id, sc.seq, &mut events)
            }
            Command::PlaceOrder {
                client_order_id,
                user_id,
                market,
                side,
                limit_price,
                quantity,
            } => self.place(
                sc.seq,
                sc.ts,
                client_order_id,
                user_id,
                market,
                side,
                limit_price,
                quantity,
                &mut events,
            ),
        }
        debug_assert!(
            self.conservation_ok(),
            "conservation invariant violated after seq {}",
            sc.seq
        );
        events
    }

    // --- conservation ---------------------------------------------------
    pub fn funds_total(&self) -> i128 {
        let wallets: i128 = self
            .wallets
            .values()
            .map(|w| w.available as i128 + w.reserved as i128)
            .sum();
        wallets + self.fees.steam as i128 + self.fees.publisher as i128
    }

    pub fn items_total(&self, market: &str) -> u128 {
        self.items
            .iter()
            .filter(|((_, m), _)| m == market)
            .map(|(_, b)| b.tradable as u128 + b.listed as u128 + b.held as u128)
            .sum()
    }

    pub fn conservation_ok(&self) -> bool {
        if self.funds_total() != self.funds_baseline {
            return false;
        }
        self.items_baseline
            .iter()
            .all(|(m, &base)| self.items_total(m) == base)
    }

    // --- observation helpers (used by tests + the demo) -----------------
    pub fn available(&self, u: UserId) -> i64 {
        self.wallets.get(&u).map(|w| w.available).unwrap_or(0)
    }
    pub fn reserved(&self, u: UserId) -> i64 {
        self.wallets.get(&u).map(|w| w.reserved).unwrap_or(0)
    }
    pub fn item_held(&self, u: UserId, m: &str) -> u64 {
        self.items
            .get(&(u, m.to_string()))
            .map(|b| b.held)
            .unwrap_or(0)
    }
    pub fn item_tradable(&self, u: UserId, m: &str) -> u64 {
        self.items
            .get(&(u, m.to_string()))
            .map(|b| b.tradable)
            .unwrap_or(0)
    }

    /// All markets that currently have a book (sorted, deterministic).
    pub fn market_names(&self) -> Vec<String> {
        self.markets.keys().cloned().collect()
    }

    /// Aggregated top-`n` price levels: bids (high→low) and asks (low→high).
    /// Each pair is `(price, total_qty_at_level)`.
    pub fn depth(&self, market: &str, n: usize) -> (DepthSide, DepthSide) {
        let Some(book) = self.markets.get(market) else {
            return (Vec::new(), Vec::new());
        };
        let level_qty = |orders: &std::collections::VecDeque<crate::book::RestingOrder>| -> Qty {
            orders.iter().map(|o| o.remaining).sum()
        };
        let bids = book
            .bids
            .iter()
            .rev()
            .take(n)
            .map(|(p, lvl)| (*p, level_qty(lvl)))
            .collect();
        let asks = book
            .asks
            .iter()
            .take(n)
            .map(|(p, lvl)| (*p, level_qty(lvl)))
            .collect();
        (bids, asks)
    }

    /// Best bid (highest) and best ask (lowest) for a market.
    pub fn top_of_book(&self, market: &str) -> (Option<Price>, Option<Price>) {
        match self.markets.get(market) {
            Some(b) => (b.best_bid(), b.best_ask()),
            None => (None, None),
        }
    }

    // --- escrow ---------------------------------------------------------
    fn drain_escrow(&mut self, ts: Ts, seq: Seq, events: &mut Vec<Event>) {
        while let Some(Reverse((rts, _, _, _))) = self.escrow.peek() {
            if *rts > ts {
                break;
            }
            let Reverse((_, user, market, qty)) = self.escrow.pop().unwrap();
            let bal = self.items.entry((user, market.clone())).or_default();
            bal.held -= qty;
            bal.tradable += qty;
            events.push(Event::EscrowReleased {
                seq,
                user_id: user,
                market,
                quantity: qty,
            });
        }
    }

    // --- order placement + matching + settlement ------------------------
    #[allow(clippy::too_many_arguments)]
    fn place(
        &mut self,
        seq: Seq,
        ts: Ts,
        client_order_id: String,
        user_id: UserId,
        market: String,
        side: Side,
        limit_price: Price,
        mut quantity: Qty,
        events: &mut Vec<Event>,
    ) {
        let key = (user_id, client_order_id.clone());
        if let Some(&orig) = self.dedup.get(&key) {
            events.push(Event::Duplicate {
                seq,
                client_order_id,
                original_order_id: orig,
            });
            return;
        }

        match side {
            Side::Buy => {
                let cost = limit_price as i128 * quantity as i128;
                if cost > i64::MAX as i128 {
                    events.push(Event::OrderRejected {
                        seq,
                        client_order_id,
                        user_id,
                        reason: RejectReason::BadRequest,
                    });
                    return;
                }
                let w = self.wallets.entry(user_id).or_default();
                if (w.available as i128) < cost {
                    events.push(Event::OrderRejected {
                        seq,
                        client_order_id,
                        user_id,
                        reason: RejectReason::InsufficientFunds,
                    });
                    return;
                }
                w.available -= cost as i64;
                w.reserved += cost as i64;
            }
            Side::Sell => {
                let bal = self.items.entry((user_id, market.clone())).or_default();
                if bal.tradable < quantity {
                    events.push(Event::OrderRejected {
                        seq,
                        client_order_id,
                        user_id,
                        reason: RejectReason::InsufficientItems,
                    });
                    return;
                }
                bal.tradable -= quantity;
                bal.listed += quantity;
            }
        }

        let order_id = seq; // unique + deterministic
        self.dedup.insert(key, order_id);
        events.push(Event::OrderAccepted {
            seq,
            order_id,
            user_id,
            market: market.clone(),
            side,
            price: limit_price,
            quantity,
        });

        let fills = self.match_fills(&market, side, user_id, limit_price, &mut quantity);
        for f in fills {
            self.settle(
                seq,
                ts,
                order_id,
                &market,
                side,
                user_id,
                limit_price,
                &f,
                events,
            );
        }

        if quantity > 0 {
            self.markets.entry(market.clone()).or_default().rest(
                side,
                RestingOrder {
                    order_id,
                    user_id,
                    remaining: quantity,
                    limit_price,
                },
            );
            self.order_loc.insert(order_id, (market, side, limit_price));
        }
    }

    /// Mutates only the book; returns fills and decrements `remaining`.
    /// Self-trade prevention: skip the taker's own resting orders, continue.
    fn match_fills(
        &mut self,
        market: &str,
        taker_side: Side,
        taker_user: UserId,
        limit: Price,
        remaining: &mut Qty,
    ) -> Vec<Fill> {
        let mut fills = Vec::new();
        let mut filled_makers: Vec<OrderId> = Vec::new();
        if let Some(book) = self.markets.get_mut(market) {
            let prices: Vec<Price> = match taker_side {
                Side::Buy => book.asks.range(..=limit).map(|(p, _)| *p).collect(),
                Side::Sell => book.bids.range(limit..).rev().map(|(p, _)| *p).collect(),
            };
            for price in prices {
                if *remaining == 0 {
                    break;
                }
                let opp = match taker_side {
                    Side::Buy => &mut book.asks,
                    Side::Sell => &mut book.bids,
                };
                let Some(level) = opp.get_mut(&price) else {
                    continue;
                };
                let mut i = 0;
                while i < level.len() && *remaining > 0 {
                    if level[i].user_id == taker_user {
                        i += 1; // skip self
                        continue;
                    }
                    let maker = &mut level[i];
                    let fill = (*remaining).min(maker.remaining);
                    fills.push(Fill {
                        maker_order: maker.order_id,
                        maker_user: maker.user_id,
                        exec_price: price,
                        qty: fill,
                    });
                    maker.remaining -= fill;
                    *remaining -= fill;
                    if maker.remaining == 0 {
                        let done = level.remove(i).unwrap();
                        filled_makers.push(done.order_id);
                        // do not advance i: the next order shifts into position i
                    } else {
                        i += 1;
                    }
                }
                if level.is_empty() {
                    opp.remove(&price);
                }
            }
        }
        for oid in filled_makers {
            self.order_loc.remove(&oid);
        }
        fills
    }

    #[allow(clippy::too_many_arguments)]
    fn settle(
        &mut self,
        seq: Seq,
        ts: Ts,
        taker_order: OrderId,
        market: &str,
        taker_side: Side,
        taker_user: UserId,
        taker_limit: Price,
        f: &Fill,
        events: &mut Vec<Event>,
    ) {
        let gross = f.exec_price as i128 * f.qty as i128;
        let steam_fee = gross * self.fee_cfg.steam_bps as i128 / 10_000;
        let game_fee = gross * self.fee_cfg.game_bps as i128 / 10_000;
        let fee = steam_fee + game_fee;

        // Identify buyer (reserves funds) and seller (reserves items).
        // For a taker-sell, the resting maker is the buyer and executes at its own limit (= exec_price).
        let (buyer, buyer_limit, seller) = match taker_side {
            Side::Buy => (taker_user, taker_limit, f.maker_user),
            Side::Sell => (f.maker_user, f.exec_price, taker_user),
        };

        {
            let w = self.wallets.entry(buyer).or_default();
            let reserved_for = buyer_limit as i128 * f.qty as i128;
            let refund = (buyer_limit as i128 - f.exec_price as i128) * f.qty as i128;
            w.reserved -= reserved_for as i64;
            w.available += refund as i64;
        }
        self.items
            .entry((buyer, market.to_string()))
            .or_default()
            .held += f.qty;
        self.escrow.push(Reverse((
            ts + self.cooldown_ns,
            buyer,
            market.to_string(),
            f.qty,
        )));

        self.items
            .entry((seller, market.to_string()))
            .or_default()
            .listed -= f.qty;
        self.wallets.entry(seller).or_default().available += (gross - fee) as i64;
        self.fees.steam += steam_fee as i64;
        self.fees.publisher += game_fee as i64;

        events.push(Event::Trade {
            seq,
            market: market.to_string(),
            maker_order: f.maker_order,
            taker_order,
            price: f.exec_price,
            quantity: f.qty,
        });
    }

    fn cancel(&mut self, user_id: UserId, order_id: OrderId, seq: Seq, events: &mut Vec<Event>) {
        let Some((market, side, price)) = self.order_loc.get(&order_id).cloned() else {
            events.push(Event::OrderRejected {
                seq,
                client_order_id: String::new(),
                user_id,
                reason: RejectReason::UnknownOrder,
            });
            return;
        };
        let Some(book) = self.markets.get_mut(&market) else {
            return;
        };
        let Some(removed) = book.remove(side, price, order_id) else {
            return;
        };
        if removed.user_id != user_id {
            // not the owner: re-rest and reject
            self.markets.get_mut(&market).unwrap().rest(side, removed);
            events.push(Event::OrderRejected {
                seq,
                client_order_id: String::new(),
                user_id,
                reason: RejectReason::BadRequest,
            });
            return;
        }
        self.order_loc.remove(&order_id);
        match side {
            Side::Buy => {
                let amt = removed.limit_price as i128 * removed.remaining as i128;
                let w = self.wallets.entry(user_id).or_default();
                w.reserved -= amt as i64;
                w.available += amt as i64;
            }
            Side::Sell => {
                let bal = self.items.entry((user_id, market.clone())).or_default();
                bal.listed -= removed.remaining;
                bal.tradable += removed.remaining;
            }
        }
        events.push(Event::OrderCanceled { seq, order_id });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sc(seq: Seq, ts: Ts, command: Command) -> SeqCommand {
        SeqCommand { seq, ts, command }
    }

    fn place(
        seq: Seq,
        ts: Ts,
        coid: &str,
        user: UserId,
        side: Side,
        price: Price,
        qty: Qty,
    ) -> SeqCommand {
        sc(
            seq,
            ts,
            Command::PlaceOrder {
                client_order_id: coid.into(),
                user_id: user,
                market: "m".into(),
                side,
                limit_price: price,
                quantity: qty,
            },
        )
    }

    #[test]
    fn deposit_and_mint_set_baselines() {
        let mut e = Engine::new(FeeConfig::default(), 0);
        e.apply(sc(
            1,
            0,
            Command::Deposit {
                user_id: 1,
                amount: 10_000,
            },
        ));
        e.apply(sc(
            2,
            0,
            Command::MintItems {
                user_id: 2,
                market: "m".into(),
                quantity: 5,
            },
        ));
        assert_eq!(e.funds_total(), 10_000);
        assert_eq!(e.items_total("m"), 5);
        assert!(e.conservation_ok());
    }

    #[test]
    fn crossing_orders_trade_at_maker_price() {
        let mut e = Engine::new(
            FeeConfig {
                steam_bps: 0,
                game_bps: 0,
            },
            0,
        );
        e.apply(sc(
            1,
            0,
            Command::Deposit {
                user_id: 1,
                amount: 1_000_000,
            },
        ));
        e.apply(sc(
            2,
            0,
            Command::MintItems {
                user_id: 2,
                market: "m".into(),
                quantity: 10,
            },
        ));
        e.apply(place(3, 0, "s1", 2, Side::Sell, 100, 5)); // resting ask @100
        let ev = e.apply(place(4, 0, "b1", 1, Side::Buy, 105, 3)); // taker buy crosses
        let trade = ev.iter().find_map(|e| match e {
            Event::Trade {
                price, quantity, ..
            } => Some((*price, *quantity)),
            _ => None,
        });
        assert_eq!(trade, Some((100, 3))); // trades at maker (ask) price, qty 3
        assert!(e.conservation_ok());
    }

    #[test]
    fn buyer_over_reservation_is_refunded() {
        let mut e = Engine::new(
            FeeConfig {
                steam_bps: 0,
                game_bps: 0,
            },
            0,
        );
        e.apply(sc(
            1,
            0,
            Command::Deposit {
                user_id: 1,
                amount: 1_000,
            },
        ));
        e.apply(sc(
            2,
            0,
            Command::MintItems {
                user_id: 2,
                market: "m".into(),
                quantity: 10,
            },
        ));
        e.apply(place(3, 0, "s1", 2, Side::Sell, 100, 1)); // ask @100
        e.apply(place(4, 0, "b1", 1, Side::Buy, 120, 1)); // buyer limit 120, fills @100
        assert_eq!(e.available(1), 900); // reserved 120, paid 100, refunded 20
        assert_eq!(e.reserved(1), 0);
        assert!(e.conservation_ok());
    }

    #[test]
    fn cancel_refunds_reservation() {
        let mut e = Engine::new(FeeConfig::default(), 0);
        e.apply(sc(
            1,
            0,
            Command::Deposit {
                user_id: 1,
                amount: 1_000,
            },
        ));
        e.apply(place(2, 0, "b1", 1, Side::Buy, 100, 5)); // rests, reserves 500
        assert_eq!(e.reserved(1), 500);
        let ev = e.apply(sc(
            3,
            0,
            Command::Cancel {
                user_id: 1,
                order_id: 2,
            },
        ));
        assert!(ev
            .iter()
            .any(|e| matches!(e, Event::OrderCanceled { order_id: 2, .. })));
        assert_eq!(e.reserved(1), 0);
        assert_eq!(e.available(1), 1_000);
        assert!(e.conservation_ok());
    }

    #[test]
    fn self_trade_is_skipped() {
        let mut e = Engine::new(
            FeeConfig {
                steam_bps: 0,
                game_bps: 0,
            },
            0,
        );
        e.apply(sc(
            1,
            0,
            Command::Deposit {
                user_id: 1,
                amount: 1_000_000,
            },
        ));
        e.apply(sc(
            2,
            0,
            Command::MintItems {
                user_id: 1,
                market: "m".into(),
                quantity: 10,
            },
        ));
        e.apply(place(3, 0, "s1", 1, Side::Sell, 100, 5)); // user 1 ask
        let ev = e.apply(place(4, 0, "b1", 1, Side::Buy, 105, 5)); // user 1 buy — must NOT self-trade
        assert!(!ev.iter().any(|e| matches!(e, Event::Trade { .. })));
        assert!(e.conservation_ok());
    }

    #[test]
    fn held_items_release_after_cooldown_on_tick() {
        let mut e = Engine::new(
            FeeConfig {
                steam_bps: 0,
                game_bps: 0,
            },
            1_000,
        );
        e.apply(sc(
            1,
            0,
            Command::Deposit {
                user_id: 1,
                amount: 1_000_000,
            },
        ));
        e.apply(sc(
            2,
            0,
            Command::MintItems {
                user_id: 2,
                market: "m".into(),
                quantity: 10,
            },
        ));
        e.apply(place(3, 0, "s1", 2, Side::Sell, 100, 4));
        e.apply(place(4, 0, "b1", 1, Side::Buy, 100, 4)); // buyer holds 4 @ ts 0, release_ts = 1000
        assert_eq!(e.item_held(1, "m"), 4);
        e.apply(sc(5, 999, Command::Tick)); // before cooldown
        assert_eq!(e.item_held(1, "m"), 4);
        let ev = e.apply(sc(6, 1_000, Command::Tick)); // at cooldown
        assert!(ev
            .iter()
            .any(|e| matches!(e, Event::EscrowReleased { quantity: 4, .. })));
        assert_eq!(e.item_held(1, "m"), 0);
        assert_eq!(e.item_tradable(1, "m"), 4);
        assert!(e.conservation_ok());
    }
}

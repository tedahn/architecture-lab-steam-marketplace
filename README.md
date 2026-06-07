# Architecture Lab — Steam Marketplace Matching Engine

> **Architecture Lab** is a series where I recreate the backend architectures of well-known tech
> companies from their public and observable designs — for exploration and learning. Each lab
> rebuilds one system from scratch in a clean codebase, documents exactly what's authentic vs.
> simplified, and proves the interesting properties with tests.

This lab recreates the **matching engine behind the Steam Community Market**: the system that
matches buy orders against sell listings, settles item-and-fund transfers with escrow, and fans
live market data out to clients — built on the **LMAX Disruptor** pattern used by real exchanges.

**▶ Live walkthrough:** <https://tedahn.github.io/architecture-lab-steam-marketplace/>

![Live dashboard — order book, trade tape, throughput & p99 meters, and a conservation banner that stays green while ~180k orders/sec flow through the engine](docs/dashboard.png)

---

## What this recreates

The Steam Community Market is, underneath the cosmetics, a **central limit order book**: every
`"AK-47 | Redline (Field-Tested)"` of the same wear band is fungible and trades on one book keyed
by `market_hash_name`. Buyers place buy orders; sellers place sell listings; when a buy price
crosses the lowest ask, they trade. This project rebuilds that core with the machinery a real
low-latency exchange uses:

- a single-threaded, deterministic **matching + settlement core** (no I/O, no clock, no RNG);
- a sequenced, journaled command stream through a **ring buffer** (the LMAX Disruptor);
- a **write-ahead log** with snapshot + **bit-exact replay**;
- exactly-once settlement with **escrow holds** and a **buyer-funded fee** split;
- **synchronous primary-backup replication** with epoch-fenced, zero-loss failover;
- a live **WebSocket dashboard**.

## Authentic vs. simplified

Honest accounting, since this is the point of the series:

| Faithful to real systems | Deliberately simplified / out of scope |
|---|---|
| LMAX Disruptor architecture: sequencer → ring buffer → barrier consumers (journaller, replicator, matcher) | Single market focus in the live demo (engine is multi-market) |
| Price-time-priority CLOB matching, partial fills, self-trade prevention | Fungible **item counts**, not unique 64-bit `assetid`s with float wear/stickers |
| Sequenced "time as an input event" → deterministic replay (no clock/RNG in the core) | Stubbed auth — no OAuth / Steam Guard; no payment rails; no anti-fraud |
| WAL with CRC framing, torn-tail recovery, group commit | 2-node HA, not N-node Raft; epoch fencing rejects a *returning* stale primary, but partition-time split-brain needs an external witness (designed, not built) |
| Synchronous replication with **ack-before-commit** → provable zero acked-order loss | The matcher is an exchange-grade CLOB that *generalizes* Steam's simpler buy-order/listing matcher |
| Integer money, exactly-once settlement, conservation invariants | — |
| Steam-observable model: fungible matching by `market_hash_name`, buy-order vs. sell-listing, post-trade cooldown, buyer-funded fee (5% Steam + game fee) | — |

> **Source honesty:** Valve's marketplace internals are **not** open source. This is a *plausible
> reconstruction* from (a) the publicly documented **LMAX Disruptor** pattern, (b) **observable**
> Steam Market behavior, and (c) the **SteamKit** project's reverse-engineered protocol docs —
> not from Valve's code. Inspired by Steam; not affiliated with Valve.

## Quick start

```bash
# the live demo: server + browser dashboard
just serve                       # → http://localhost:8080   (order gateway: tcp :9001)
just load                        # in another shell: flood the gateway with orders
docker compose up --build        # …or the whole thing in containers

# the proofs
cargo test --all                 # matching, conservation, determinism, e2e smoke, failover
cargo bench -p engine-core       # matching throughput
just demo-failover               # kill -9 a primary mid-flood → standby promotes, zero loss
```

## What's verified

Every claim is backed by a runnable check — **20 tests, all green** (`cargo test --all`):

- **Conservation** — money and items are never created or destroyed; a `proptest` hammers it
  with random order sequences (`crates/engine-core/tests/properties.rs`).
- **Determinism** — replaying the WAL reproduces the exact SHA-256 state hash
  (`node/tests/determinism.rs`); the core reads no clock and no RNG.
- **Idempotency** — a duplicate `client_order_id` never creates a second order.
- **Failover** — kill the primary mid-flood and the standby's state hash equals the primary's at
  the instant of death: zero acked-order loss, plus idempotent retry and epoch fencing
  (`crates/replication/tests/failover.rs`).
- **End-to-end** — the server streams a `conservation: true` frame over WebSocket
  (`server/tests/smoke.rs`).

CI runs `cargo fmt --check`, `cargo clippy -D warnings`, and `cargo test --all` on every push.

## Performance

Single-threaded matching core (`cargo bench -p engine-core`):

```
engine/apply_10k_orders   ~3.56 ms / 10k orders   ≈ 2.8 M order-applies/sec
```

Two separate numbers by design: this **isolated core** throughput, and the **end-to-end** live
rate the dashboard shows (~180k/sec, TCP gateway + WS fan-out + group-committed durability).

## High availability

Primary-backup replication with **provable zero acked-order loss** (`just demo-failover`):

```
● committed 3003 ops  (end-to-end 122/s with synchronous replication)
💥  kill -9 primary
● standby promoted → epoch 2
● state hashes match    = true
RESULT: 0 acked orders lost · 0 items duplicated · invariant HELD ✓
```

`commit()` returns only after the standby has persisted + acked, so every committed order survives
the kill; the standby's state hash equals the primary's at the instant of death. Epoch fencing
rejects a returning stale primary; a duplicate retry on the promoted node is rejected.

## Architecture & layout

The deterministic core (`engine-core`) is pure — no I/O, no clock, no RNG — so it's both fast and
replayable. Full design write-up and Mermaid diagrams live in
[`docs/superpowers/specs/`](docs/superpowers/specs/).

| Crate | Responsibility |
|-------|----------------|
| `protocol` | Shared types (`Command`, `Event`, `SeqCommand`) + bincode codec |
| `engine-core` | Deterministic match + settle + escrow + dedup; conservation, state hash, depth |
| `sequencer` | Monotonic seq+ts stamping, CRC-framed WAL, torn-tail recovery, group commit |
| `replication` | Primary-backup: synchronous commit, epoch fencing, promotion, `kill -9` failover |
| `node` | Headless durable driver — `publish → fsync → apply → emit` |
| `server` | Live server: engine thread + TCP order gateway + axum WebSocket + static dashboard |
| `load-gen` | Floods the gateway with synthetic market flow |
| `dashboard/` · `web/` | Vanilla-JS dashboard, and the Pages landing page |

## License

MIT — see [`LICENSE`](LICENSE).

# Steam-Style Marketplace Matching Engine

A deterministic, durable order-matching engine modeled on the Steam Community Market and
built on the LMAX Disruptor pattern: a single-threaded core (matching **+** settlement),
a write-ahead log with deterministic replay, escrow + buyer-funded fees, and a live
WebSocket dashboard.

![Live dashboard — order book, trade tape, throughput & p99 meters, and a conservation banner that stays green while ~180k orders/sec flow through the engine](docs/dashboard.png)

> **[Animated walkthrough → `docs/index.html`](docs/index.html)** — a GitHub-Pages-ready landing page that explains the architecture in motion: a self-running order book, the data-flow pipeline, a replay-hash that locks to identity, and the `kill -9` failover beat.

## Quick start

```bash
# 1. the live demo: server + browser dashboard
just serve                       # → http://localhost:8080  (gateway: tcp :9001)
just load                        # in another shell: flood the gateway with orders

# or the whole thing in containers
docker compose up --build

# 2. the proofs
cargo test --all                 # matching, conservation (proptest), determinism, e2e smoke, failover
cargo bench -p engine-core       # matching throughput
just demo-failover               # kill -9 a primary mid-flood → standby promotes, zero loss
cargo run -p node                # headless: sample stream → events + conservation + state hash
```

Open the dashboard and run `just load` — the **throughput** meter climbs, the **order book**
and **trade tape** go live, and the **conservation banner** stays green (`Σfunds`/`Σitems`
constant) while thousands of trades execute.

## Why it's correct (proven, not asserted)

- **Conservation:** money and items are never created or destroyed — `proptest` over random
  command sequences (`crates/engine-core/tests/properties.rs`).
- **Determinism:** replaying the WAL reproduces the exact sha256 state hash
  (`node/tests/determinism.rs`); the core reads no clock and no RNG.
- **Idempotency:** a duplicate `client_order_id` never creates a second order.
- **End-to-end:** the server streams a `conservation:true` Metrics frame over WebSocket
  (`server/tests/smoke.rs`).

## Performance

Single-threaded matching core (`cargo bench -p engine-core`):

```
engine/apply_10k_orders   ~3.56 ms / 10k orders   ≈ 2.8 M order-applies/sec
```

Reported as two separate numbers by design: this **isolated core** throughput, and the
**end-to-end** rate the dashboard shows under live load (TCP gateway + WS fan-out).

## High availability

Primary-backup replication with **provable zero acked-order loss** (`just demo-failover`):

```
● committed 3003 ops  (end-to-end 122/s with synchronous replication)
💥  kill -9 primary
● standby promoted → epoch 2
● state hashes match    = true
RESULT: 0 acked orders lost · 0 items duplicated · invariant HELD ✓
```

The primary `commit()`s only after the standby has persisted + acked, so every committed
order survives the kill; the standby's state hash equals the primary's at the instant of
death — that equality *is* the zero-loss proof. Epoch fencing rejects a returning stale
primary, and a duplicate `client_order_id` retried on the promoted node is rejected.
(The 122/s vs 2.8M/s gap is the honest cost of fsync + synchronous replication per order.)
Tests: `cargo test -p replication`.

## Layout

| Crate | Responsibility |
|-------|----------------|
| `protocol` | Shared types (`Command`, `Event`, `SeqCommand`) + bincode codec |
| `engine-core` | Deterministic match + settle + escrow + dedup; conservation, state hash, depth |
| `sequencer` | Monotonic seq+ts stamping, CRC-framed WAL, torn-tail recovery |
| `node` | Headless synchronous driver (`publish → fsync → apply → emit`) |
| `replication` | Primary-backup: synchronous commit, epoch fencing, promotion, `kill -9` failover |
| `server` | Live server: engine thread + TCP order gateway + axum WebSocket + static dashboard |
| `load-gen` | Floods the gateway with synthetic orders |
| `dashboard/` | Vanilla-JS dashboard: book ladder, trade tape, throughput/p99 meters, conservation banner |

See `docs/superpowers/specs/` for the design + Mermaid architecture diagrams, and
`docs/superpowers/plans/` for the implementation plans — **Plans 1–3 all implemented**
(core engine · live demo layer · high availability).

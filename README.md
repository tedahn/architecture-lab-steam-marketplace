# Steam-Style Marketplace Matching Engine

A deterministic, durable order-matching engine modeled on the Steam Community Market and
built on the LMAX Disruptor pattern: a single-threaded core (matching **+** settlement),
a write-ahead log with deterministic replay, escrow + buyer-funded fees, and a live
WebSocket dashboard.

## Quick start

```bash
# 1. the live demo: server + browser dashboard
just serve                       # → http://localhost:8080  (gateway: tcp :9001)
just load                        # in another shell: flood the gateway with orders

# or the whole thing in containers
docker compose up --build

# 2. the proofs
cargo test --all                 # matching, conservation (proptest), determinism, e2e smoke
cargo bench -p engine-core       # matching throughput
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

## Layout

| Crate | Responsibility |
|-------|----------------|
| `protocol` | Shared types (`Command`, `Event`, `SeqCommand`) + bincode codec |
| `engine-core` | Deterministic match + settle + escrow + dedup; conservation, state hash, depth |
| `sequencer` | Monotonic seq+ts stamping, CRC-framed WAL, torn-tail recovery |
| `node` | Headless synchronous driver (`publish → fsync → apply → emit`) |
| `server` | Live server: engine thread + TCP order gateway + axum WebSocket + static dashboard |
| `load-gen` | Floods the gateway with synthetic orders |
| `dashboard/` | Vanilla-JS dashboard: book ladder, trade tape, throughput/p99 meters, conservation banner |

See `docs/superpowers/specs/` for the design + Mermaid architecture diagrams, and
`docs/superpowers/plans/` for the implementation plans.
**Plan 3 (high availability — replication, epoch fencing, `kill -9` zero-loss failover)
builds on this.**

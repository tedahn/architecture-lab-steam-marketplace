# Steam-Style Marketplace Matching Engine

A deterministic, durable order-matching engine modeled on the Steam Community Market and
built on the LMAX Disruptor pattern. **Plan 1 (this milestone):** the core engine —
price-time matching, settlement with escrow + buyer-funded fees, idempotency, a CRC-framed
write-ahead log with deterministic replay, and conservation/determinism proofs.

## Run

```bash
cargo run -p node     # runs a sample stream, prints events + conservation + state hash
cargo test --all      # matching, conservation (proptest), determinism (replay == live)
```

## Why it's correct

- **Conservation:** money and items are never created or destroyed — proven by `proptest`
  over random command sequences (`crates/engine-core/tests/properties.rs`).
- **Determinism:** replaying the WAL reproduces the exact state hash
  (`node/tests/determinism.rs`); the core reads no clock and no RNG.
- **Idempotency:** a duplicate `client_order_id` never creates a second order.

## Layout

| Crate | Responsibility |
|-------|----------------|
| `protocol` | Shared types (`Command`, `Event`, `SeqCommand`) + bincode codec |
| `engine-core` | Deterministic match + settle + escrow + dedup; conservation + state hash |
| `sequencer` | Monotonic seq+ts stamping, CRC-framed WAL, torn-tail recovery |
| `node` | Synchronous durable driver (`publish → fsync → apply → emit`) |

See `docs/superpowers/specs/` for the full design and architecture diagrams, and
`docs/superpowers/plans/` for the implementation plans. Plans 2 (async ring, egress gate,
network, dashboard, benchmarks) and 3 (high availability) build on this core.

//! Primary-backup replication for the matching engine.
//!
//! The primary journals each command locally, ships it to a standby over TCP, and only
//! considers it **committed** once the standby has persisted + acked it — so every
//! committed (client-acked) order survives a primary `kill -9`. The standby applies the
//! same sequenced stream and, on the primary's death, promotes (bumping an **epoch** that
//! fences any returning stale primary).

mod primary;
mod standby;
mod wire;

pub use primary::Primary;
pub use standby::Standby;

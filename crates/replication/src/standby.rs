use crate::wire::{read_frame, write_frame, Record};
use engine_core::{Engine, FeeConfig};
use protocol::{decode, encode, Event, Seq, SeqCommand};
use sequencer::Wal;
use std::io;
use std::net::TcpStream;
use std::path::Path;

/// The hot replica. Persists + applies the primary's stream and can self-promote.
pub struct Standby {
    engine: Engine,
    wal: Wal,
    persisted_seq: Seq,
    epoch: u64,
}

impl Standby {
    pub fn new(wal_path: &Path, fee: FeeConfig, cooldown_ns: i64, epoch: u64) -> io::Result<Self> {
        // Recover any existing WAL into the engine first (catch-up on restart).
        let recovered = Wal::replay(wal_path)?;
        let mut engine = Engine::new(fee, cooldown_ns);
        let mut persisted_seq = 0;
        for sc in &recovered {
            engine.apply(sc.clone());
            persisted_seq = sc.seq;
        }
        let wal = Wal::open(wal_path)?;
        Ok(Self {
            engine,
            wal,
            persisted_seq,
            epoch,
        })
    }

    /// Follow a primary connection until it drops (death) or sends a stale (fenced) record.
    /// Each record is persisted + applied **before** acking, so an ack implies durability.
    pub fn follow(&mut self, stream: &mut TcpStream) -> io::Result<()> {
        loop {
            let frame = match read_frame(stream) {
                Ok(f) => f,
                Err(_) => return Ok(()), // primary disconnected → promotable
            };
            let rec: Record = decode(&frame).expect("decode record");
            if rec.epoch < self.epoch {
                return Ok(()); // fence a stale primary (lower epoch)
            }
            self.epoch = rec.epoch;
            self.wal.append(&rec.sc)?;
            self.wal.sync()?;
            self.engine.apply(rec.sc.clone());
            self.persisted_seq = rec.sc.seq;
            write_frame(stream, &encode(&self.persisted_seq))?;
        }
    }

    /// Promote to primary, bumping the epoch so a returning old primary is fenced.
    pub fn promote(&mut self) -> u64 {
        self.epoch += 1;
        self.epoch
    }

    /// Apply locally as the new primary (used after promotion, e.g. idempotent client retries).
    pub fn apply(&mut self, sc: SeqCommand) -> io::Result<Vec<Event>> {
        self.wal.append(&sc)?;
        self.wal.sync()?;
        self.persisted_seq = sc.seq;
        Ok(self.engine.apply(sc))
    }

    pub fn state_hash(&self) -> [u8; 32] {
        self.engine.state_hash()
    }
    pub fn persisted_seq(&self) -> Seq {
        self.persisted_seq
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn conservation_ok(&self) -> bool {
        self.engine.conservation_ok()
    }
}

use crate::wire::{read_frame, write_frame, Record};
use engine_core::{Engine, FeeConfig};
use protocol::{decode, encode, Command, Seq, Ts};
use sequencer::Sequencer;
use std::io;
use std::net::TcpStream;
use std::path::Path;

/// The active node. Owns its own engine + WAL, and replicates synchronously to a standby.
pub struct Primary {
    engine: Engine,
    seqr: Sequencer,
    stream: TcpStream,
    epoch: u64,
    committed_seq: Seq,
}

impl Primary {
    pub fn connect(
        standby_addr: &str,
        wal_path: &Path,
        fee: FeeConfig,
        cooldown_ns: i64,
        epoch: u64,
        clock: impl FnMut() -> Ts + Send + 'static,
    ) -> io::Result<Self> {
        let seqr = Sequencer::open(wal_path, clock)?;
        let engine = Engine::new(fee, cooldown_ns);
        let stream = TcpStream::connect(standby_addr)?;
        stream.set_nodelay(true).ok();
        Ok(Self {
            engine,
            seqr,
            stream,
            epoch,
            committed_seq: 0,
        })
    }

    /// Durably journal locally, replicate to the standby, await its ack, then apply.
    /// Returns the committed seq. The order is durable on **both** nodes before this returns —
    /// this is what makes "zero acked-order loss" a guarantee rather than a hope.
    pub fn commit(&mut self, command: Command) -> io::Result<Seq> {
        let sc = self.seqr.publish(command)?; // local WAL + fsync + seq/ts
        let rec = Record {
            epoch: self.epoch,
            sc: sc.clone(),
        };
        write_frame(&mut self.stream, &encode(&rec))?;
        loop {
            let ack = read_frame(&mut self.stream)?;
            let acked: Seq = decode(&ack).expect("decode ack");
            if acked >= sc.seq {
                break;
            }
        }
        self.engine.apply(sc.clone());
        self.committed_seq = sc.seq;
        Ok(sc.seq)
    }

    pub fn state_hash(&self) -> [u8; 32] {
        self.engine.state_hash()
    }
    pub fn committed_seq(&self) -> Seq {
        self.committed_seq
    }
    pub fn conservation_ok(&self) -> bool {
        self.engine.conservation_ok()
    }
}

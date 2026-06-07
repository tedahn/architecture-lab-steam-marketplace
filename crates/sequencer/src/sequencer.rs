use crate::wal::Wal;
use protocol::{Command, Seq, SeqCommand, Ts};
use std::path::Path;

/// Stamps monotonic seq + ts, journals durably, and yields the SeqCommand.
/// A clock closure supplies ts; ONLY the sequencer reads time.
pub struct Sequencer {
    wal: Wal,
    next_seq: Seq,
    clock: Box<dyn FnMut() -> Ts + Send>,
}

impl Sequencer {
    pub fn open(path: &Path, clock: impl FnMut() -> Ts + Send + 'static) -> std::io::Result<Self> {
        let recovered = Wal::replay(path)?;
        let next_seq = recovered.last().map(|r| r.seq + 1).unwrap_or(1);
        Ok(Self {
            wal: Wal::open(path)?,
            next_seq,
            clock: Box::new(clock),
        })
    }

    /// The recovered command log (replay into a fresh engine on startup).
    pub fn recover(path: &Path) -> std::io::Result<Vec<SeqCommand>> {
        Wal::replay(path)
    }

    /// Durably journal a command, returning the stamped, committed SeqCommand.
    pub fn publish(&mut self, command: Command) -> std::io::Result<SeqCommand> {
        let sc = SeqCommand {
            seq: self.next_seq,
            ts: (self.clock)(),
            command,
        };
        self.wal.append(&sc)?;
        self.wal.sync()?; // durable per publish (used by node + replication)
        self.next_seq += 1;
        Ok(sc)
    }

    /// Append + stamp seq/ts WITHOUT an fsync — the caller batches durability via [`Sequencer::sync`].
    /// This is group commit: the live server buffers many orders and fsyncs once per tick.
    pub fn publish_buffered(&mut self, command: Command) -> std::io::Result<SeqCommand> {
        let sc = SeqCommand {
            seq: self.next_seq,
            ts: (self.clock)(),
            command,
        };
        self.wal.append(&sc)?;
        self.next_seq += 1;
        Ok(sc)
    }

    /// Flush buffered records to disk (group commit).
    pub fn sync(&mut self) -> std::io::Result<()> {
        self.wal.sync()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seqs_are_monotonic_and_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wal.log");
        {
            let mut s = Sequencer::open(&path, || 0).unwrap();
            assert_eq!(s.publish(Command::Tick).unwrap().seq, 1);
            assert_eq!(s.publish(Command::Tick).unwrap().seq, 2);
        }
        // reopen → next seq continues from the durable log
        let mut s = Sequencer::open(&path, || 0).unwrap();
        assert_eq!(s.publish(Command::Tick).unwrap().seq, 3);
        assert_eq!(Sequencer::recover(&path).unwrap().len(), 3);
    }
}

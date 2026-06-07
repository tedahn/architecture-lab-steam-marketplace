use protocol::{decode, encode, SeqCommand};
use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::path::Path;

/// Record framing on disk: [len: u32 LE][crc32: u32 LE][payload: bincode(SeqCommand)]
pub struct Wal {
    file: File,
}

impl Wal {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(path)?;
        Ok(Self { file })
    }

    pub fn append(&mut self, sc: &SeqCommand) -> std::io::Result<()> {
        let payload = encode(sc);
        let crc = crc32fast::hash(&payload);
        let len = payload.len() as u32;
        self.file.write_all(&len.to_le_bytes())?;
        self.file.write_all(&crc.to_le_bytes())?;
        self.file.write_all(&payload)?;
        Ok(())
    }

    pub fn sync(&mut self) -> std::io::Result<()> {
        self.file.sync_all()
    }

    /// Read all CRC-valid records; stop at the first invalid/short (torn) record.
    pub fn replay(path: &Path) -> std::io::Result<Vec<SeqCommand>> {
        let f = match File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        let mut r = BufReader::new(f);
        let mut out = Vec::new();
        loop {
            let mut hdr = [0u8; 8];
            if r.read_exact(&mut hdr).is_err() {
                break; // clean EOF or torn header
            }
            let len = u32::from_le_bytes(hdr[0..4].try_into().unwrap()) as usize;
            let crc = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
            let mut payload = vec![0u8; len];
            if r.read_exact(&mut payload).is_err() {
                break; // torn body
            }
            if crc32fast::hash(&payload) != crc {
                break; // corrupt → truncate here
            }
            match decode::<SeqCommand>(&payload) {
                Some(sc) => out.push(sc),
                None => break,
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::*;

    fn cmd(seq: Seq) -> SeqCommand {
        SeqCommand {
            seq,
            ts: seq as i64,
            command: Command::Tick,
        }
    }

    #[test]
    fn append_then_replay_returns_records_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wal.log");
        {
            let mut w = Wal::open(&path).unwrap();
            w.append(&cmd(1)).unwrap();
            w.append(&cmd(2)).unwrap();
            w.sync().unwrap();
        }
        let recs = Wal::replay(&path).unwrap();
        assert_eq!(recs.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![1, 2]);
    }

    #[test]
    fn torn_tail_record_is_truncated_on_replay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wal.log");
        {
            let mut w = Wal::open(&path).unwrap();
            w.append(&cmd(1)).unwrap();
            w.sync().unwrap();
        }
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&[0xFF, 0xFF, 0x00]).unwrap();
        f.sync_all().unwrap();
        let recs = Wal::replay(&path).unwrap();
        assert_eq!(recs.len(), 1); // torn tail dropped, good record kept
        assert_eq!(recs[0].seq, 1);
    }
}

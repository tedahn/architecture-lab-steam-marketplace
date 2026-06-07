use protocol::SeqCommand;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

/// One replicated record: a sequenced command tagged with the primary's epoch.
#[derive(Serialize, Deserialize)]
pub(crate) struct Record {
    pub epoch: u64,
    pub sc: SeqCommand,
}

/// Length-prefixed framing: `[len: u32 LE][payload]`.
pub(crate) fn write_frame<W: Write>(w: &mut W, bytes: &[u8]) -> std::io::Result<()> {
    w.write_all(&(bytes.len() as u32).to_le_bytes())?;
    w.write_all(bytes)?;
    w.flush()
}

pub(crate) fn read_frame<R: Read>(r: &mut R) -> std::io::Result<Vec<u8>> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

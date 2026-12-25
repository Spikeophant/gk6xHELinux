//! How often each key was pressed, which the keyboard counts itself. Found in
//! wgwoods' disassembly of an older GK64 firmware: 04 01 copies 512 bytes, one
//! LE32 for each of 128 keys. Its neighbors 04 02 and 04 04 clear them. Never sent.
use super::{Link, Read, packet_crc};
use crate::{Page, Result, hex};
use std::io::Error;

pub const KEYS: usize = 128;
const CHUNK: usize = 56;
const BYTES: usize = KEYS * 4;
const PARTS: usize = BYTES.div_ceil(CHUNK);

/// Offset and size of a part.
pub(super) fn span(part: u8) -> (u16, u8) {
    let start = (usize::from(part) * CHUNK).min(BYTES);
    (start as u16, CHUNK.min(BYTES - start) as u8)
}

fn answer(part: u8, page: &Page) -> Result<&[u8]> {
    let (offset, size) = span(part);
    let bad = |why| Err(Error::other(format!("Counts: {why}: {}", hex(&page[..8]))));
    if page[6..8] != packet_crc(page) {
        return bad("wrong checksum");
    }
    if page[..2] != [4, 1] || page[2..4] != offset.to_le_bytes() || page[5] != size {
        return bad("refused, or an answer to something else");
    }
    Ok(&page[8..8 + usize::from(size)])
}

pub fn read(dev: &mut impl Link) -> Result<[u32; KEYS]> {
    let mut bytes = vec![];
    for part in 0..PARTS as u8 {
        bytes.extend_from_slice(answer(part, &dev.read(Read::Counts { part })?)?);
    }
    let mut out = [0; KEYS];
    for (count, four) in out.iter_mut().zip(bytes.chunks_exact(4)) {
        *count = u32::from_le_bytes(four.try_into().unwrap());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Vec<u8>, bool);
    impl Link for Fake {
        fn read(&mut self, what: Read) -> Result<Page> {
            let mut page = what.request();
            assert_eq!(page[..2], [4, 1]);
            let start = usize::from(u16::from_le_bytes([page[2], page[3]]));
            let size = usize::from(page[5]);
            page[8..8 + size].copy_from_slice(&self.0[start..start + size]);
            if self.1 {
                page[2..6].fill(0);
            }
            let sum = packet_crc(&page);
            page[6..8].copy_from_slice(&sum);
            Ok(page)
        }
    }

    #[test]
    fn all_keys_are_read() {
        let bytes: Vec<u8> = (0..KEYS as u32).flat_map(|n| (n * 1000).to_le_bytes()).collect();
        let counts = read(&mut Fake(bytes.clone(), false)).unwrap();
        assert!((0..KEYS).all(|n| counts[n] == n as u32 * 1000));
        // The firmware answers without offset and size if it does not like them.
        assert!(read(&mut Fake(bytes, true)).unwrap_err().to_string().contains("refused"));
        assert_eq!((span(0), span(9), PARTS), ((0, 56), (504, 8), 10));
    }
}

//! Lighting that is stored in the keyboard and works without a program. Only
//! layer 3 (Fn+R) for now. There is no way to read a layer, so what it held is lost.
//! The owner approved that on 2026-12-25. The format is from GK6X and GK61-RGB-Software
//! (MIT), and facts from GK64-RGB, which was tested on another GK64.
use super::light::{LIGHTS, Picture, Port, Write, finish, known};
use crate::{Result, hex};
use std::io::{Error, Write as Out};
use std::time::Duration;

const CHUNK: usize = 56;
/// Effects a layer can hold. Fn+[ and ] step through them.
const SLOTS: usize = 32;
const HEADER: usize = SLOTS * 16;
const FRAME: usize = LIGHTS * 4;

/// A part of the stored lighting. Only `blocks` makes them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub(super) offset: u16,
    pub(super) size: u8,
    pub(super) data: [u8; CHUNK],
}

/// One still picture. All slots point at it, so it shows whichever is chosen.
fn blocks(picture: &Picture) -> Vec<Block> {
    let mut all = vec![];
    for _ in 0..SLOTS {
        // Offset and number of frames, then of rules, which a still one has none of.
        for number in [HEADER as u32, 1, 0, 0] {
            all.extend(number.to_le_bytes());
        }
    }
    // Colors for every light, held for one step, and the size.
    all.extend([0, 1]);
    all.extend((FRAME as u16).to_le_bytes());
    for [r, g, b] in picture {
        all.extend([*r, *g, *b, 255]);
    }
    all.chunks(CHUNK)
        .enumerate()
        .map(|(n, part)| {
            let mut data = [0; CHUNK];
            data[..part.len()].copy_from_slice(part);
            Block { offset: (n * CHUNK) as u16, size: part.len() as u8, data }
        })
        .collect()
}

fn store(dev: &mut impl Port, picture: &Picture, out: &mut impl Out) -> Result<()> {
    dev.write(Write::Ping)?;
    let erased = dev.write(Write::EraseLighting)?;
    writeln!(out, "Erased the lighting of layer 3: {}", hex(&erased[..8]))?;
    if erased[1] != 0 {
        return Err(Error::other("The keyboard did not erase the lighting of layer 3"));
    }
    let all = blocks(picture);
    for (n, &block) in all.iter().enumerate() {
        // The firmware compares each block with what it stored before it says 1.
        let page = dev.write(Write::StoreLighting(block))?;
        if page[1] != 1 {
            return Err(Error::other(format!(
                "Block {} of {} was not stored: {}. The lighting of layer 3 is incomplete, run this again",
                n + 1, all.len(), hex(&page[..8])
            )));
        }
    }
    writeln!(out, "Stored and checked by the keyboard: {} blocks", all.len())?;
    Ok(())
}

/// Replaces the lighting of layer 3, shows it for 15 s and goes back to the base layer.
pub fn save(dev: &mut impl Port, picture: &Picture, pause: impl Fn(Duration), out: &mut impl Out) -> Result<()> {
    known(dev)?;
    writeln!(out, "Hands off the keyboard for about 20 seconds")?;
    pause(Duration::from_secs(3));
    let done = store(dev, picture, out).and_then(|()| {
        dev.write(Write::Layer3)?;
        writeln!(out, "Now on layer 3 for 15 seconds, from its own memory")?;
        pause(Duration::from_secs(15));
        Ok(())
    });
    finish(dev, &pause, done, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::light::DARK;

    #[test]
    fn the_stored_format() {
        let mut picture = DARK;
        picture[131] = [1, 2, 3];
        let blocks = blocks(&picture);
        assert_eq!(blocks.len(), 19);
        let all: Vec<u8> = blocks.iter().flat_map(|b| b.data[..usize::from(b.size)].to_vec()).collect();
        assert_eq!(all.len(), 512 + 4 + 528);
        for slot in all[..512].chunks(16) {
            assert_eq!(slot, [0, 2, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        }
        assert_eq!(all[512..520], [0, 1, 0x10, 2, 0, 0, 0, 255]);
        assert_eq!(all[all.len() - 4..], [1, 2, 3, 255]);
        assert!(blocks.iter().enumerate().all(|(n, b)| usize::from(b.offset) == n * 56));
    }
}

//! Keys that are stored in the keyboard. Only layer 3 (Fn+R), so the base layer
//! always types as before. A layer cannot be read, so each run replaces all of its
//! keys: those not named get their built-in function. The same goes for its Fn
//! combos, which are a table of their own. The format is from GK6X (MIT).
use super::keys::numbered;
use super::light::{Port, Write, finish, known};
use crate::layout::BASE;
use crate::{Result, hex, keymap};
use std::io::{Error, Write as Out};
use std::time::Duration;

/// Keys the keyboard has room for, by its answer to 01 09: 14 times 8.
const KEYS: usize = 112;
const PART: usize = 14;
/// The firmware uses what is built in.
const BUILT_IN: u32 = 0xffff_ffff;

/// Q, W, E and R change the layer with Fn, and are the way off layer 3.
const LAYER_KEYS: [u32; 4] = [0x1400, 0x1a00, 0x0800, 0x1500];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Map {
    Plain,
    Fn,
}

impl Map {
    fn name(self) -> &'static str {
        match self {
            Map::Plain => "keys",
            Map::Fn => "Fn combos",
        }
    }
}

/// 14 keys of the table. Only `Keys` makes them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyBlock {
    pub(super) map: Map,
    pub(super) offset: u16,
    pub(super) keys: [u32; PART],
}

/// Checked changes.
#[derive(Debug)]
pub struct Keys {
    map: Map,
    table: [u32; KEYS],
    phrase: &'static str,
}

/// Our action as this keyboard stores it.
fn stored(action: u32) -> Result<u32> {
    Ok(match action.to_be_bytes() {
        [0, 0, 0, 0] => 0x0200_0000,
        [0, 0, usage @ 0xe0..=0xe7, 0] => 0x0200_0000 | 1 << (usage - 0xe0),
        [0, 0, usage, 0] => 0x0200_0000 | u32::from(usage) << 8,
        [3, 0, media, 0] => 0x0300_0000 | u32::from(media),
        _ => return Err(Error::other("This keyboard cannot store that action")),
    })
}

impl Keys {
    /// KEY=ACTION, as for the GK68. Enter and Fn cannot be named, nor the layer
    /// keys in the Fn map.
    pub fn parse(map: Map, args: &[String]) -> Result<Self> {
        let changes = keymap::parse_changes(args)?;
        if map == Map::Fn && changes.iter().any(|c| LAYER_KEYS.contains(&BASE[c.0])) {
            return Err(Error::other("Fn with Q, W, E or R changes the layer and is protected"));
        }
        let mut table = [BUILT_IN; KEYS];
        for &(slot, action) in &changes {
            let (number, _) = numbered()
                .find(|&(_, key)| key == BASE[slot])
                .ok_or_else(|| Error::other("One of these keys is not on this keyboard"))?;
            table[number] = stored(action)?;
        }
        // Fn combos leave plain typing alone.
        let slots: Vec<_> = changes.iter().filter(|_| map == Map::Plain).map(|c| c.0).collect();
        Ok(Self { map, table, phrase: keymap::phrase(&slots)? })
    }

    fn blocks(&self) -> impl Iterator<Item = KeyBlock> {
        self.table.chunks_exact(PART).enumerate().map(|(n, keys)| KeyBlock {
            map: self.map,
            offset: (n * PART * 4) as u16,
            keys: keys.try_into().unwrap(),
        })
    }
}

fn erase(dev: &mut impl Port, map: Map) -> Result<()> {
    let page = dev.write(Write::EraseKeys(map))?;
    if page[1] != 0 {
        return Err(Error::other(format!("The {} of layer 3 were not erased: {}", map.name(), hex(&page[..8]))));
    }
    Ok(())
}

fn store(dev: &mut impl Port, keys: &Keys) -> Result<()> {
    erase(dev, keys.map)?;
    for (n, block) in keys.blocks().enumerate() {
        // The firmware compares each block with what it stored before it says 0.
        let page = dev.write(Write::StoreKeys(block))?;
        if page[1] != 0 {
            return Err(Error::other(format!("Block {} of 8 was not stored: {}", n + 1, hex(&page[..8]))));
        }
    }
    Ok(())
}

/// Stores the keys and changes to layer 3, where `confirm` has a phrase typed.
/// Without it layer 3 gets its built-in keys. Ends on the base layer.
pub fn save(
    dev: &mut impl Port,
    keys: &Keys,
    confirm: impl FnOnce(&str) -> Result<bool>,
    pause: impl Fn(Duration),
    out: &mut impl Out,
) -> Result<()> {
    known(dev)?;
    let name = keys.map.name();
    writeln!(out, "Replacing all {name} of layer 3. Hands off the keyboard for 3 seconds")?;
    pause(Duration::from_secs(3));
    dev.write(Write::Ping)?;
    let mut done = store(dev, keys).and_then(|()| {
        dev.write(Write::Layer3)?;
        writeln!(out, "Stored. The keyboard is on layer 3 now")?;
        if confirm(keys.phrase)? { Ok(()) } else { Err(Error::other("The phrase was not confirmed")) }
    });
    if let Err(first) = done {
        let undone = match erase(dev, keys.map) {
            Ok(()) => format!("Layer 3 has its built-in {name} again"),
            Err(error) => format!("Layer 3 may have wrong {name}, do not use Fn+R: {error}"),
        };
        done = Err(Error::other(format!("{first}. {undone}")));
    }
    finish(dev, &pause, done, out)?;
    writeln!(out, "Your {name} are kept on layer 3 only. Press Fn+R to use them, and again to leave")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::light::fake::Board;
    use super::*;

    fn keys(args: &[&str]) -> Result<Keys> {
        parse(Map::Plain, args)
    }

    fn parse(map: Map, args: &[&str]) -> Result<Keys> {
        Keys::parse(map, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn only_named_keys_change() {
        let table = keys(&["caps=esc", "ralt=none"]);
        assert!(table.is_err(), "there is no right Alt");
        let table = keys(&["caps=esc", "rctrl=rshift", "esc=mute", "delete=none"]).unwrap().table;
        let changed: Vec<_> = table.iter().enumerate().filter(|k| *k.1 != BUILT_IN).collect();
        assert_eq!(changed, [
            (8, &0x0200_0020), (47, &0x0300_00e2), (62, &0x0200_2900), (81, &0x0200_0000),
        ]);
        assert!(keys(&["enter=a"]).is_err() && keys(&["fn=a"]).is_err() && keys(&["f1=a"]).is_err());
    }

    #[test]
    fn the_frames() {
        let blocks: Vec<_> = keys(&["caps=esc"]).unwrap().blocks().collect();
        assert_eq!(blocks.len(), 8);
        // Caps Lock is number 62: block 4, place 6.
        let page = Write::StoreKeys(blocks[4]).request().unwrap();
        assert_eq!(page[..6], [0x22, 4, 224, 0, 56, 0]);
        assert_eq!(page[8 + 6 * 4..][..4], [0, 0x29, 0, 2]);
        assert_eq!(page[8..].iter().filter(|b| **b != 255).count(), 4);
        assert_eq!(Write::EraseKeys(Map::Plain).request().unwrap()[..6], [0x21, 4, 1, 0, 0, 0]);
    }

    #[test]
    fn fn_combos_have_their_own_table() {
        for name in ["q", "w", "e", "r", "enter", "fn"] {
            assert!(parse(Map::Fn, &[&format!("{name}=a")]).is_err(), "{name}");
        }
        assert!(keys(&["q=a"]).is_ok());
        let combos = parse(Map::Fn, &["m=mute"]).unwrap();
        let mut board = Board { model: 9, ..Default::default() };
        save(&mut board, &combos, |_| Ok(false), |_| (), &mut vec![]).unwrap_err();
        // Nothing here may touch the plain keys, also when it is undone.
        let pages: Vec<_> = board.sent.iter().map(|w| w.request().unwrap()).collect();
        assert_eq!(pages.iter().filter(|p| p[..6] == [0x21, 4, 7, 0, 0, 0]).count(), 2);
        assert_eq!(pages.iter().filter(|p| p[..2] == [0x31, 4] && p[4..6] == [56, 0]).count(), 8);
        assert_eq!(pages.len(), 2 + 8 + 3);
        // M is number 22: block 1, place 8.
        assert_eq!(pages[3][2..4], [56, 0]);
        assert_eq!(pages[3][8 + 8 * 4..][..4], [0xe2, 0, 0, 3]);
    }

    fn run(board: &mut Board, answer: bool) -> Result<()> {
        let mut out = vec![];
        let result = save(board, &keys(&["caps=esc"]).unwrap(), |_| Ok(answer), |_| (), &mut out);
        // Says where the keys are, but only if they were kept.
        assert_eq!(String::from_utf8(out).unwrap().contains("Press Fn+R"), result.is_ok());
        result
    }

    #[test]
    fn kept_only_when_confirmed() {
        let mut board = Board { model: 9, ..Default::default() };
        run(&mut board, true).unwrap();
        // Ping, erase, 8 blocks, layer 3, base.
        assert_eq!(board.sent.len(), 12);
        assert_eq!(board.sent.iter().filter(|w| **w == Write::EraseKeys(Map::Plain)).count(), 1);
        let mut board = Board { model: 9, ..Default::default() };
        assert!(run(&mut board, false).unwrap_err().to_string().contains("built-in keys again"));
        assert_eq!(board.sent[11..], [Write::EraseKeys(Map::Plain), Write::Base]);
        let mut board = Board { model: 10, ..Default::default() };
        assert!(run(&mut board, true).is_err() && board.sent.is_empty());
    }

    #[test]
    fn any_failure_is_undone() {
        // From the erase to the change of layer.
        for step in 1..=10 {
            let mut board = Board { model: 9, fail: vec![step], ..Default::default() };
            assert!(run(&mut board, true).unwrap_err().to_string().contains("built-in keys again"), "{step}");
            assert_eq!(board.sent[step + 1..], [Write::EraseKeys(Map::Plain), Write::Base], "{step}");
        }
        let mut board = Board { model: 9, refuse: true, ..Default::default() };
        assert!(run(&mut board, true).unwrap_err().to_string().contains("Block 1 of 8"));
        assert_eq!(board.sent[3..], [Write::EraseKeys(Map::Plain), Write::Base]);
        let mut board = Board { model: 9, fail: vec![2, 3], ..Default::default() };
        assert!(run(&mut board, true).unwrap_err().to_string().contains("do not use Fn+R"));
        assert_eq!(board.sent.last(), Some(&Write::Base));
    }
}

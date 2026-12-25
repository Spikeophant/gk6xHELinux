//! Keys, Fn combos and macros that are stored in the keyboard. Only layer 3 (Fn+R),
//! so the base layer always types as before. A layer cannot be read, so each run
//! replaces a whole table: keys not named get their built-in function. The format
//! is from GK6X (MIT) and the firmware in wgwoods' notes, see PROTOCOL.md.
use super::keys::numbered;
use super::layer::{Does, Keys, Layer, Memory};
use super::light::{Port, Write, finish, known};
use super::macros::{self, Press};
use crate::layout::BASE;
use crate::{Result, hex, keymap};
use serde_json::Value;
use std::fmt;
use std::io::{Error, Write as Out};
use std::time::Duration;

/// Keys the keyboard has room for, by its answer to 01 09: 14 times 8.
const KEYS: usize = 112;
const CHUNK: usize = 56;
/// The firmware uses what is built in.
const BUILT_IN: u32 = 0xffff_ffff;
/// Q, W, E and R change the layer with Fn, and are the way off layer 3.
const LAYER_KEYS: [u32; 4] = [0x1400, 0x1a00, 0x0800, 0x1500];

/// The tables of a layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Map {
    Plain,
    Fn,
    Macros,
}

impl Map {
    fn name(self) -> &'static str {
        match self {
            Map::Plain => "keys",
            Map::Fn => "Fn combos",
            Map::Macros => "macros",
        }
    }
}

/// A part of a table. Only `Change` makes them.
#[derive(Clone, Copy, PartialEq)]
pub struct KeyBlock {
    pub(super) map: Map,
    pub(super) offset: u16,
    pub(super) size: u8,
    pub(super) data: [u8; CHUNK],
}

/// Without the data, since errors show this and macros may be private.
impl fmt::Debug for KeyBlock {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?} at {}", self.map, self.offset)
    }
}

/// Checked tables, in the order they are written.
pub struct Change {
    tables: Vec<(Map, Vec<u8>)>,
    macros: Vec<Vec<Press>>,
    phrase: &'static str,
    /// The same by name, to remember it.
    layer: Layer,
}

pub(super) fn storable(action: u32) -> bool {
    stored(action).is_ok()
}

pub(super) fn changes_layer(slot: usize) -> bool {
    LAYER_KEYS.contains(&BASE[slot])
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

/// The table for these keys, by slot of the GK68, and what they do here.
fn table(map: Map, changes: &[(usize, u32)]) -> Result<Vec<u8>> {
    let mut table = [BUILT_IN; KEYS];
    for &(slot, value) in changes {
        if map == Map::Fn && changes_layer(slot) {
            return Err(Error::other("Fn with Q, W, E or R changes the layer and is protected"));
        }
        let (number, _) = numbered()
            .find(|&(_, key)| key == BASE[slot])
            .ok_or_else(|| Error::other("One of these keys is not on this keyboard"))?;
        if table[number] != BUILT_IN {
            return Err(Error::other("A key is listed twice"));
        }
        table[number] = value;
    }
    Ok(table.iter().flat_map(|key| key.to_le_bytes()).collect())
}

/// Fn combos leave plain typing alone, so only plain keys matter here.
fn phrase(plain: &[(usize, u32)]) -> Result<&'static str> {
    keymap::phrase(&plain.iter().map(|c| c.0).collect::<Vec<_>>())
}

impl Change {
    /// KEY=ACTION, as for the GK68. Enter and Fn cannot be named, nor the layer
    /// keys in the Fn map.
    pub fn keys(fn_map: bool, args: &[String]) -> Result<Self> {
        let map = if fn_map { Map::Fn } else { Map::Plain };
        let mut changes = keymap::parse_changes(args)?;
        let named: Keys = changes.iter().map(|&(slot, action)| (slot, Does::Action(action))).collect();
        let layer = if fn_map {
            Layer { combos: named, ..Default::default() }
        } else {
            Layer { keys: named, ..Default::default() }
        };
        for (_, action) in &mut changes {
            *action = stored(*action)?;
        }
        let phrase = phrase(if fn_map { &[] } else { &changes })?;
        Ok(Self { tables: vec![(map, table(map, &changes)?)], macros: vec![], phrase, layer })
    }

    /// A layer file, see `Layer::parse`.
    pub fn layer(file: &Value) -> Result<Self> {
        Self::of(&Layer::parse(file)?)
    }

    /// Replaces all three tables.
    pub fn of(layer: &Layer) -> Result<Self> {
        let named: Vec<_> = layer.macros.iter().collect();
        let changes = |keys: &Keys| -> Result<Vec<(usize, u32)>> {
            let value = |does: &Does| match does {
                Does::Action(action) => stored(*action),
                Does::Macro(name) => {
                    let id = named.iter().position(|m| m.0 == name);
                    macros::play(id.ok_or_else(|| Error::other(format!("No macro called {name}")))?)
                }
            };
            keys.iter().map(|(&slot, does)| Ok((slot, value(does)?))).collect()
        };
        let (plain, combos) = (changes(&layer.keys)?, changes(&layer.combos)?);
        let macros = macros::all(&named)?;
        Ok(Self {
            // Macros first, so no key ever points to one that is not there.
            tables: vec![
                (Map::Macros, macros::table(&macros)),
                (Map::Fn, table(Map::Fn, &combos)?),
                (Map::Plain, table(Map::Plain, &plain)?),
            ],
            macros,
            phrase: phrase(&plain)?,
            layer: layer.clone(),
        })
    }

    fn names(&self) -> String {
        self.tables.iter().map(|t| t.0.name()).collect::<Vec<_>>().join(", ")
    }
}

/// Keys and Fn combos for the driver layer, which holds them only while it is on.
/// Its macro keys only tell the computer their number, which then has to play them.
#[derive(Default)]
pub struct LiveKeys {
    pub(super) blocks: Vec<KeyBlock>,
    pub(super) macros: Vec<Vec<Press>>,
}

impl Change {
    pub fn live(self) -> LiveKeys {
        let tables = self.tables.iter().filter(|t| t.0 != Map::Macros);
        LiveKeys { blocks: tables.flat_map(|(map, table)| blocks(*map, table)).collect(), macros: self.macros }
    }
}

fn blocks(map: Map, table: &[u8]) -> impl Iterator<Item = KeyBlock> {
    table.chunks(CHUNK).enumerate().map(move |(n, part)| {
        let mut data = [0; CHUNK];
        data[..part.len()].copy_from_slice(part);
        KeyBlock { map, offset: (n * CHUNK) as u16, size: part.len() as u8, data }
    })
}

fn erase(dev: &mut impl Port, map: Map) -> Result<()> {
    let page = dev.write(Write::EraseKeys(map))?;
    if page[1] != 0 {
        return Err(Error::other(format!("The {} of layer 3 were not erased: {}", map.name(), hex(&page[..8]))));
    }
    Ok(())
}

fn store(dev: &mut impl Port, change: &Change) -> Result<()> {
    for (map, table) in &change.tables {
        erase(dev, *map)?;
        for (n, block) in blocks(*map, table).enumerate() {
            // The firmware compares each block with what it stored before it says 0.
            let page = dev.write(Write::StoreKeys(block))?;
            if page[1] != 0 {
                return Err(Error::other(format!(
                    "Block {} of the {} was not stored: {}", n + 1, map.name(), hex(&page[..8])
                )));
            }
        }
    }
    Ok(())
}

/// All of them, even if one fails. Plain keys first, they matter most.
fn undo(dev: &mut impl Port, change: &Change) -> Result<()> {
    change.tables.iter().rev().map(|t| erase(dev, t.0)).fold(Ok(()), |all, one| all.and(one))
}

/// Stores the tables and changes to layer 3, where `confirm` has a phrase typed.
/// Without it layer 3 gets what is built in. Ends on the base layer. What layer 3
/// has then goes to the memory.
pub fn save(
    dev: &mut impl Port,
    change: &Change,
    memory: &Memory,
    confirm: impl FnOnce(&'static str) -> Result<bool>,
    pause: impl Fn(Duration),
    out: &mut impl Out,
) -> Result<()> {
    known(dev)?;
    let names = change.names();
    writeln!(out, "Replacing all {names} of layer 3. Hands off the keyboard for 3 seconds")?;
    pause(Duration::from_secs(3));
    dev.write(Write::Ping)?;
    let maps: Vec<_> = change.tables.iter().map(|t| t.0).collect();
    let known = memory.forget(&maps)?;
    let mut done = store(dev, change).and_then(|()| {
        dev.write(Write::Layer3)?;
        writeln!(out, "Stored. The keyboard is on layer 3 now")?;
        if confirm(change.phrase)? { Ok(()) } else { Err(Error::other("The phrase was not confirmed")) }
    });
    let nothing = Layer::default();
    let mut holds = Some(&change.layer);
    if let Err(first) = done {
        let undone = undo(dev, change);
        holds = undone.is_ok().then_some(&nothing);
        let undone = match undone {
            Ok(()) => format!("Layer 3 has its built-in {names} again"),
            Err(error) => format!("Layer 3 may have wrong {names}, do not use Fn+R: {error}"),
        };
        done = Err(Error::other(format!("{first}. {undone}")));
    }
    // The keyboard is fine without it.
    if let Some(Err(error)) = holds.map(|layer| memory.keep(known, layer, &maps)) {
        writeln!(out, "This computer will not remember what is on layer 3: {error}")?;
    }
    finish(dev, &pause, done, out)?;
    writeln!(out, "Your {names} are kept on layer 3 only. Press Fn+R to use them, and again to leave")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::light::fake::Board;
    use super::*;

    fn keys(args: &[&str]) -> Result<Change> {
        parse(false, args)
    }

    fn parse(fn_map: bool, args: &[&str]) -> Result<Change> {
        Change::keys(fn_map, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn only_named_keys_change() {
        let table = keys(&["caps=esc", "ralt=none"]);
        assert!(table.is_err(), "there is no right Alt");
        let table = keys(&["caps=esc", "rctrl=rshift", "esc=mute", "delete=none"]).unwrap().tables.remove(0).1;
        let table: Vec<_> = table.as_chunks().0.iter().map(|k| u32::from_le_bytes(*k)).collect();
        let changed: Vec<_> = table.iter().enumerate().filter(|k| *k.1 != BUILT_IN).collect();
        assert_eq!(changed, [
            (8, &0x0200_0020), (47, &0x0300_00e2), (62, &0x0200_2900), (81, &0x0200_0000),
        ]);
        assert!(keys(&["enter=a"]).is_err() && keys(&["fn=a"]).is_err() && keys(&["f1=a"]).is_err());
    }

    #[test]
    fn the_frames() {
        let change = keys(&["caps=esc"]).unwrap();
        let blocks: Vec<_> = blocks(Map::Plain, &change.tables[0].1).collect();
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
            assert!(parse(true, &[&format!("{name}=a")]).is_err(), "{name}");
        }
        assert!(keys(&["q=a"]).is_ok());
        let combos = parse(true, &["m=mute"]).unwrap();
        let mut board = Board { model: 9, ..Default::default() };
        save(&mut board, &combos, &Memory(None), |_| Ok(false), |_| (), &mut vec![]).unwrap_err();
        // Nothing here may touch the plain keys, also when it is undone.
        let pages: Vec<_> = board.sent.iter().map(|w| w.request().unwrap()).collect();
        assert_eq!(pages.iter().filter(|p| p[..6] == [0x21, 4, 7, 0, 0, 0]).count(), 2);
        assert_eq!(pages.iter().filter(|p| p[..2] == [0x31, 4] && p[4..6] == [56, 0]).count(), 8);
        assert_eq!(pages.len(), 2 + 8 + 3);
        // M is number 22: block 1, place 8.
        assert_eq!(pages[3][2..4], [56, 0]);
        assert_eq!(pages[3][8 + 8 * 4..][..4], [0xe2, 0, 0, 3]);
    }

    #[test]
    fn a_whole_layer() {
        let file = serde_json::from_str(include_str!("../../layers/gk64-example.json")).unwrap();
        let change = Change::layer(&file).unwrap();
        let mut board = Board { model: 9, ..Default::default() };
        save(&mut board, &change, &Memory(None), |_| Ok(true), |_| (), &mut vec![]).unwrap();
        let count = |op, kind| {
            board.sent.iter().filter(|w| {
                let page = w.request().unwrap();
                page[0] == op && page[1] == 4 && (op != 0x21 || page[2] == kind)
            }).count()
        };
        assert_eq!([count(0x21, 4), count(0x21, 7), count(0x21, 1)], [1; 3]);
        // Two macros of 512 bytes, in parts of 56.
        assert_eq!([count(0x25, 0), count(0x31, 0), count(0x22, 0)], [19, 8, 8]);
        let last = board.sent.iter().map(|w| w.request().unwrap()).rfind(|p| p[0] == 0x25).unwrap();
        assert_eq!((&last[2..6], last[4]), (&[240, 3, 16, 0][..], 16));
        // Fn+C, number 12, plays macro 1, the second by name. Fn+H is 17.
        let key = |n: usize| &change.tables[1].1[n * 4..][..4];
        assert_eq!((key(12), key(17)), (&[1, 0, 1, 10][..], &[0, 0, 1, 10][..]));

        // Every failure clears all three.
        for step in 1..=board.sent.len() - 2 {
            let mut board = Board { model: 9, fail: vec![step], ..Default::default() };
            let error = save(&mut board, &change, &Memory(None), |_| Ok(true), |_| (), &mut vec![]).unwrap_err();
            assert!(error.to_string().contains("again"), "{error}");
            assert_eq!(board.sent[step + 1..], [
                Write::EraseKeys(Map::Plain), Write::EraseKeys(Map::Fn), Write::EraseKeys(Map::Macros), Write::Base,
            ]);
        }
    }

    #[test]
    fn live_keys() {
        let file = serde_json::from_str(include_str!("../../layers/gk64-example.json")).unwrap();
        let live = Change::layer(&file).unwrap().live();
        assert_eq!((live.blocks.len(), live.macros.len()), (16, 2));
        let mut set = vec![];
        for block in &live.blocks {
            let page = Write::LiveKeys(*block).request().unwrap();
            assert_eq!((page[0], page[4], page[5]), (0x16, 0, 56));
            assert!([1, 2].contains(&page[1]));
            for (n, key) in page[8..].as_chunks::<4>().0.iter().enumerate() {
                if *key != [255; 4] {
                    set.push((page[1], usize::from(page[2]) / 4 + usize::from(page[3]) * 64 + n, *key));
                }
            }
        }
        // Fn+C and Fn+H are macros, Fn+M is mute, and Caps Lock is Escape.
        assert_eq!(set, [(2, 12, [1, 0, 1, 10]), (2, 17, [0, 0, 1, 10]), (2, 22, [0xe2, 0, 0, 3]), (1, 62, [0, 0x29, 0, 2])]);
        let change = Change::layer(&file).unwrap();
        let one = blocks(Map::Macros, &change.tables[0].1).next().unwrap();
        assert!(Write::LiveKeys(one).request().is_err());
    }

    #[test]
    fn bad_layers_are_refused_without_showing_macros() {
        let layer = |text: &str| Change::layer(&serde_json::from_str(text).unwrap());
        for text in [
            r#"[]"#, r#"{"key": {}}"#, r#"{"keys": 1}"#, r#"{"keys": {"enter": "a"}}"#, r#"{"fn": {"r": "a"}}"#,
            r#"{"fn": {"a": "macro:x"}}"#, r#"{"keys": {"caps": "a", "capslock": "b"}}"#, r#"{"keys": {"a": 1}}"#,
            r#"{"macros": {"x": {"type": "secreté"}}}"#, r#"{"macros": {"x": {"press": ["secret"]}}}"#,
            r#"{"macros": {"x": "secret"}}"#,
        ] {
            let error = layer(text).err().unwrap_or_else(|| panic!("{text}")).to_string();
            assert!(!error.contains("secret"), "{error}");
        }
        let change = layer(r#"{"macros": {"x": {"type": "secret"}}}"#).unwrap();
        for block in blocks(Map::Macros, &change.tables[0].1) {
            let shown = format!("{:?}", Write::StoreKeys(block));
            assert_eq!(shown, format!("StoreKeys(Macros at {})", block.offset));
        }
    }

    fn run(board: &mut Board, answer: bool) -> Result<()> {
        let mut out = vec![];
        let result = save(board, &keys(&["caps=esc"]).unwrap(), &Memory(None), |_| Ok(answer), |_| (), &mut out);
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
        assert!(run(&mut board, true).unwrap_err().to_string().contains("Block 1 of the keys"));
        assert_eq!(board.sent[3..], [Write::EraseKeys(Map::Plain), Write::Base]);
        let mut board = Board { model: 9, fail: vec![2, 3], ..Default::default() };
        assert!(run(&mut board, true).unwrap_err().to_string().contains("do not use Fn+R"));
        assert_eq!(board.sent.last(), Some(&Write::Base));
    }

    #[test]
    fn what_is_stored_is_remembered() {
        let path = std::env::temp_dir().join(format!("gk68-memory-{}.json", std::process::id()));
        let memory = Memory::at(path.clone());
        let file = serde_json::from_str(include_str!("../../layers/gk64-example.json")).unwrap();
        let layer = Layer::parse(&file).unwrap();
        let all = Change::of(&layer).unwrap();
        let write = |change: &Change, yes, fail: &[usize]| {
            let mut board = Board { model: 9, fail: fail.to_vec(), ..Default::default() };
            save(&mut board, change, &memory, |_| Ok(yes), |_| (), &mut vec![]).is_ok()
        };
        // The other two parts are still unknown.
        assert!(write(&keys(&["a=b"]).unwrap(), true, &[]) && memory.layer().is_none());
        assert!(write(&all, true, &[]) && memory.layer().unwrap() == layer);
        // Only the keys change, and only they are cleared without the phrase.
        assert!(write(&keys(&["a=b"]).unwrap(), true, &[]));
        let now = memory.layer().unwrap();
        assert!(now.combos == layer.combos && now.macros == layer.macros);
        assert_eq!(now.keys, Keys::from([(9, Does::Action(0x0500))]));
        assert!(!write(&keys(&["a=c"]).unwrap(), false, &[]));
        assert!(memory.layer().unwrap() == Layer { keys: Keys::new(), ..layer.clone() });
        // The keyboard did not even take the first write, so nothing changed.
        assert!(!write(&all, true, &[0]) && memory.layer().is_some());
        // Undoing failed too, so nobody knows.
        assert!(!write(&all, true, &[1, 2]) && memory.layer().is_none());
        assert!(!path.exists());
    }
}

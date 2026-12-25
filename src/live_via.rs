//! Changes VIA keyboards. Every change is read back with everything else the
//! keyboard can tell, and undone if anything is off. Lighting is only stored
//! for good after that check. Keys and the knob are stored at once.
use crate::Result;
use crate::decode::usage;
use crate::keymap::phrase_from;
use crate::live_keymap::STUCK;
use crate::via::{Board, Lighting, Link, Report, State, keycode, read, read_lighting};
use serde_json::{Value, json};
use std::io::{Error, Write as Out};
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(100);

/// Something that can be assigned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Spot {
    Key { layer: u8, row: u8, col: u8 },
    Knob { layer: u8, clockwise: bool },
}

/// A checked request that changes something. Only this file can make one.
#[derive(Clone, Debug, PartialEq)]
pub struct Write(Report);

impl Write {
    fn new(head: &[u8]) -> Self {
        let mut out = [0; 32];
        out[..head.len()].copy_from_slice(head);
        Self(out)
    }

    fn assign(board: &Board, spot: Spot, code: u16) -> Result<Self> {
        // The bootloader, the EEPROM reset, and the maker's own boot keys.
        if (0x7c00..=0x7c03).contains(&code) || board.never.contains(&code) {
            return Err(Error::other(format!("{} may not be assigned", keycode(code, board.custom))));
        }
        let [high, low] = code.to_be_bytes();
        let count = board.layers.len() as u8;
        match spot {
            Spot::Key { layer, row, col }
                if layer < count
                    && board.keys.iter().any(|line| line.contains(&(row, col)))
                    && !board.locked.contains(&(row, col)) =>
            {
                Ok(Self::new(&[0x05, layer, row, col, high, low]))
            }
            Spot::Knob { layer, clockwise } if layer < count => {
                Ok(Self::new(&[0x15, layer, 0, clockwise.into(), high, low]))
            }
            _ => Err(Error::other("This key may not be changed")),
        }
    }

    fn light(value: u8, data: &[u8]) -> Self {
        Self::new(&[&[0x07, 3, value], data].concat())
    }

    /// Stores the lighting as it is now.
    fn keep_lighting() -> Self {
        Self::new(&[0x09, 3])
    }

    pub fn bytes(&self) -> &Report {
        &self.0
    }

    /// None if the report answers something else.
    pub fn answer(&self, reply: &Report) -> Option<Result<()>> {
        if reply[1..] != self.0[1..] {
            return None;
        }
        match reply[0] {
            first if first == self.0[0] => Some(Ok(())),
            0xff => Some(Err(Error::other("The keyboard refused the change"))),
            _ => None,
        }
    }
}

/// What a window or command may assign. The reset key is left out.
pub fn choices(board: &Board) -> Vec<u16> {
    let plain = (0..=1).chain(4..=82).chain([101]).chain(104..=115).chain(224..=231);
    let media = 0xa8..=0xc2;
    let custom = (0..board.custom.len() as u16).map(|n| 0x7e00 + n);
    plain
        .chain(media)
        .chain([0x5200, 0x5201])
        .chain(0x7820..=0x782a)
        .chain(custom.filter(|code| *code != board.reset && !board.never.contains(code)))
        .collect()
}

/// New values. None leaves a setting as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub keys: Vec<(Spot, u16)>,
    pub effect: Option<u8>,
    pub brightness: Option<u8>,
    pub speed: Option<u8>,
    /// Hue and saturation.
    pub color: Option<(u8, u8)>,
}

fn place<'a>(state: &'a mut State, board: &Board, spot: Spot) -> Option<&'a mut u16> {
    match spot {
        Spot::Key { layer, row, col } => {
            let at = usize::from(row) * usize::from(board.cols) + usize::from(col);
            state.layers.get_mut(usize::from(layer))?.get_mut(at)
        }
        Spot::Knob { layer, clockwise } => {
            Some(&mut state.knob.as_mut().ok()?.get_mut(usize::from(layer))?[usize::from(clockwise)])
        }
    }
}

impl Change {
    fn on(&self, board: &Board, old: &State) -> Result<State> {
        let mut out = old.clone();
        let allowed = choices(board);
        for &(spot, code) in &self.keys {
            if !allowed.contains(&code) {
                return Err(Error::other(format!("{} may not be assigned", keycode(code, board.custom))));
            }
            *place(&mut out, board, spot).ok_or_else(|| Error::other("No such key"))? = code;
        }
        if (self.effect, self.brightness, self.speed, self.color) != (None, None, None, None) {
            let light = out.lighting.as_mut().map_err(|e| Error::other(e.clone()))?;
            light.effect = self.effect.unwrap_or(light.effect);
            light.brightness = self.brightness.unwrap_or(light.brightness);
            light.speed = self.speed.unwrap_or(light.speed);
            (light.hue, light.saturation) = self.color.unwrap_or((light.hue, light.saturation));
            if usize::from(light.effect) >= board.effects.len() {
                return Err(Error::other("No such effect"));
            }
        }
        Ok(out)
    }
}

/// The key and knob requests that turn one state into another. An error if the
/// states differ somewhere that may not be written.
fn assignments(board: &Board, from: &State, to: &State) -> Result<Vec<Write>> {
    // Today's numbers would do something else there, up to starting the bootloader.
    if board.old {
        return Err(Error::other(format!("Nothing can be written to the {} yet", board.usb.name)));
    }
    let shape = |s: &State| (s.layers.len(), s.knob.as_ref().map(Vec::len).ok());
    if shape(from) != shape(to) {
        return Err(Error::other("These settings are from a different keyboard"));
    }
    let mut out = vec![];
    for (layer, (a, b)) in from.layers.iter().zip(&to.layers).enumerate() {
        for (i, (_, &code)) in a.iter().zip(b).enumerate().filter(|(_, (x, y))| x != y) {
            let (row, col) = ((i / usize::from(board.cols)) as u8, (i % usize::from(board.cols)) as u8);
            out.push(Write::assign(board, Spot::Key { layer: layer as u8, row, col }, code)?);
        }
    }
    if let (Ok(a), Ok(b)) = (&from.knob, &to.knob) {
        for (layer, (a, b)) in a.iter().zip(b).enumerate() {
            for clockwise in [false, true].into_iter().filter(|&c| a[usize::from(c)] != b[usize::from(c)]) {
                let spot = Spot::Knob { layer: layer as u8, clockwise };
                out.push(Write::assign(board, spot, b[usize::from(clockwise)])?);
            }
        }
    }
    Ok(out)
}

fn light(dev: &mut impl Link, to: &mut Lighting, exact: bool, pause: &impl Fn(Duration)) -> Result<()> {
    let now = read_lighting(dev)?;
    if now.effect != to.effect {
        dev.write(&Write::light(2, &[to.effect]))?;
    }
    if now.speed != to.speed {
        dev.write(&Write::light(3, &[to.speed]))?;
    }
    if (now.hue, now.saturation) != (to.hue, to.saturation) {
        dev.write(&Write::light(4, &[to.hue, to.saturation]))?;
    }
    pause(SETTLE);
    if now.brightness == to.brightness {
        return Ok(());
    }
    // The firmware scales brightness and rounds down, so the value read may be
    // a little lower than the one sent. One of the next few gives it exactly.
    let want = to.brightness;
    let mut got = vec![];
    for n in want..=want.saturating_add(3) {
        dev.write(&Write::light(1, &[n]))?;
        pause(SETTLE);
        let read = read_lighting(dev)?.brightness;
        if read == want {
            return Ok(());
        }
        got.push(read);
    }
    if exact || want.abs_diff(got[0]) > 3 {
        return Err(Error::other(format!("brightness reads {}, not {want}", got[0])));
    }
    dev.write(&Write::light(1, &[want]))?;
    to.brightness = got[0];
    pause(SETTLE);
    Ok(())
}

/// Writes what differs, then reads everything. Returns what is there now, which
/// is `to` but for a rounded brightness.
fn apply(
    dev: &mut impl Link,
    board: &Board,
    from: &State,
    to: &State,
    exact: bool,
    pause: &impl Fn(Duration),
) -> Result<State> {
    let mut to = to.clone();
    // Every request must be valid before the first one is sent.
    for write in assignments(board, from, &to)? {
        dev.write(&write)?;
        pause(SETTLE);
    }
    if from.lighting != to.lighting {
        if let Ok(lighting) = &mut to.lighting {
            light(dev, lighting, exact, pause)?;
        }
    }
    let got = read(dev, board)?;
    if let Some(what) = differs(&got, &to) {
        return Err(Error::other(format!("unexpected values in {what}")));
    }
    Ok(got)
}

pub(crate) fn differs(a: &State, b: &State) -> Option<&'static str> {
    [
        ("the keys", a.layers != b.layers),
        ("the knob", a.knob != b.knob),
        ("the lighting", a.lighting != b.lighting),
        ("the firmware version", (a.protocol, a.firmware) != (b.protocol, b.firmware)),
    ]
    .into_iter()
    .find_map(|(name, differs)| differs.then_some(name))
}

/// Puts everything back, from whatever is there now.
fn undo(dev: &mut impl Link, board: &Board, old: &State, pause: &impl Fn(Duration)) -> Result<()> {
    let mut once = || {
        let now = read(dev, board)?;
        apply(dev, board, &now, old, true, pause).map(|_| ())
    };
    once().or_else(|_| once())
}

pub(crate) fn record(board: &Board, state: &State) -> Value {
    let light = state.lighting.as_ref().ok();
    json!({
        "kind": "via_original",
        "keyboard": board.usb.name,
        "protocol": state.protocol,
        "firmware": state.firmware,
        "layers": state.layers,
        "knob": state.knob.as_ref().ok(),
        "lighting": light.map(|l| [l.effect, l.brightness, l.speed, l.hue, l.saturation]),
    })
}

/// Something to type with keys that stay the same, if a layer for typing changes.
fn must_type(board: &Board, old: &State, new: &State) -> Result<Option<&'static str>> {
    let pairs = old.layers.iter().zip(&new.layers).take(usize::from(board.typing_layers));
    let changed: Vec<u16> = pairs
        .flat_map(|(a, b)| a.iter().zip(b).filter(|(x, y)| x != y).map(|(x, _)| *x))
        .collect();
    if changed.is_empty() {
        return Ok(None);
    }
    let free = |c: char| {
        let name = if c == ' ' { "Space".into() } else { c.to_uppercase().to_string() };
        !changed.iter().any(|&code| (4..=82).contains(&code) && usage(code as u8) == name)
    };
    phrase_from(free).map(Some)
}

pub fn set(
    dev: &mut impl Link,
    board: &Board,
    change: &Change,
    save: impl FnOnce(&Value) -> Result<()>,
    confirm: impl FnOnce(&'static str) -> Result<bool>,
    pause: impl Fn(Duration),
    out: &mut impl Out,
) -> Result<()> {
    let _ = writeln!(out, "Reading everything first");
    let old = read(dev, board)?;
    let new = change.on(board, &old)?;
    if new == old {
        let _ = writeln!(out, "Already set. Nothing was written.");
        return Ok(());
    }
    // Both ways must be possible.
    assignments(board, &old, &new)?;
    assignments(board, &new, &old)?;
    let phrase = must_type(board, &old, &new)?;
    save(&record(board, &old))?;
    let _ = writeln!(out, "Writing");
    let mut kept = false;
    let result = apply(dev, board, &old, &new, false, &pause).and_then(|now| {
        let _ = writeln!(out, "Verified   nothing else changed");
        if let Some(phrase) = phrase
            && !matches!(confirm(phrase), Ok(true))
        {
            return Err(Error::other("The phrase was not confirmed"));
        }
        if now.lighting != old.lighting {
            kept = true;
            dev.write(&Write::keep_lighting())?;
        }
        Ok(())
    });
    let Err(e) = result else {
        return Ok(());
    };
    let mut back = undo(dev, board, &old, &pause);
    if back.is_ok() && kept {
        back = dev.write(&Write::keep_lighting());
    }
    Err(Error::other(match back {
        Ok(()) => format!("{e}. The old settings are back and verified"),
        Err(undo) => format!("{e}. {STUCK}: {undo}. Restore the saved settings"),
    }))
}

/// Keys, knob and lighting from a backup.
pub fn restore(
    dev: &mut impl Link,
    board: &Board,
    file: &Value,
    pause: impl Fn(Duration),
    out: &mut impl Out,
) -> Result<()> {
    let now = read(dev, board)?;
    let bad = || Error::other("Not a usable backup of this keyboard");
    let parse = || -> Option<State> {
        let mut saved = now.clone();
        saved.layers = serde_json::from_value(file["layers"].clone()).ok()?;
        if let Ok(knob) = &mut saved.knob {
            *knob = serde_json::from_value(file["knob"].clone()).ok()?;
        }
        if let Ok(light) = &mut saved.lighting {
            let [effect, brightness, speed, hue, saturation] =
                serde_json::from_value(file["lighting"].clone()).ok()?;
            *light = Lighting { effect, brightness, speed, hue, saturation };
        }
        let size = usize::from(board.rows) * usize::from(board.cols);
        // Also compares the keyboard, its firmware, and that nothing is extra.
        (saved.layers.iter().all(|l| l.len() == size) && record(board, &saved) == *file)
            .then_some(saved)
    };
    let saved = parse().ok_or_else(bad)?;
    assignments(board, &now, &saved)?;
    if saved == now {
        let _ = writeln!(out, "Already matches the saved settings. Nothing was written.");
        return Ok(());
    }
    undo(dev, board, &saved, &pause)
        .and_then(|()| dev.write(&Write::keep_lighting()))
        .map_err(|e| Error::other(format!("RESTORE NOT VERIFIED: {e}")))?;
    let _ = writeln!(out, "Restored   everything matches the backup");
    Ok(())
}

/// The first live use of each write. One step of speed, then a key and a knob
/// direction on the last layer, each put back before the next.
pub fn test(
    dev: &mut impl Link,
    board: &Board,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Out,
) -> Result<()> {
    let old = read(dev, board)?;
    let layer = old.layers.len() as u8 - 1;
    let (row, col) = board.spare;
    let speed = old.lighting.as_ref().map_err(|e| Error::other(e.clone()))?.speed;
    let speed = if speed == 0 { 1 } else { speed - 1 };
    let steps = [
        ("lighting speed", Change { speed: Some(speed), ..Change::default() }),
        ("one key", Change { keys: vec![(Spot::Key { layer, row, col }, 0)], ..Change::default() }),
        ("the knob", Change { keys: vec![(Spot::Knob { layer, clockwise: true }, 0)], ..Change::default() }),
    ];
    let mut states = vec![];
    for (name, change) in &steps {
        let new = change.on(board, &old)?;
        assignments(board, &old, &new)?;
        assignments(board, &new, &old)?;
        if new == old {
            return Err(Error::other(format!("Nothing to change for {name}. Nothing was written")));
        }
        states.push((name, new));
    }
    save(&record(board, &old))?;
    let mut failed = vec![];
    for (name, new) in states {
        let written = apply(dev, board, &old, &new, true, &pause);
        undo(dev, board, &old, &pause)
            .map_err(|e| Error::other(format!("{STUCK} for {name}: {e}. Restore the saved settings")))?;
        match written {
            Ok(_) => _ = writeln!(out, "Passed     {name}, changed and put back"),
            Err(e) => {
                let _ = writeln!(out, "FAILED     {name}: {e}. It is back as it was");
                failed.push(*name);
            }
        }
    }
    // The lighting is as it was, so storing it changes nothing.
    match dev.write(&Write::keep_lighting()) {
        Ok(()) => _ = writeln!(out, "Passed     storing the lighting was accepted"),
        Err(e) => {
            let _ = writeln!(out, "FAILED     storing the lighting: {e}");
            failed.push("storing the lighting");
        }
    }
    if let Some(what) = differs(&read(dev, board)?, &old) {
        return Err(Error::other(format!("CHANGED BY THE TEST: {what}")));
    }
    if failed.is_empty() { Ok(()) } else { Err(Error::other(format!("Failed: {}", failed.join(", ")))) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::if68::IF68;
    use crate::via::Read;

    #[derive(Clone)]
    struct Sim {
        keys: Vec<u8>,
        knob: [[u16; 2]; 4],
        /// Effect, brightness as stored, speed, hue, saturation.
        light: [u8; 5],
        stored: [u8; 5],
        writes: Vec<Report>,
        /// Writes that are answered but do nothing, counted from 1.
        ignored: Vec<usize>,
        /// Key writes also change this byte of the keys.
        spill: Option<usize>,
        refuses: Option<u8>,
    }

    const SIZE: usize = 160;
    const MAX: u16 = 160;

    fn sim() -> Sim {
        // A to 0 on the first keys of the board, on all layers.
        let mut keys = vec![0; SIZE * 4];
        for layer in 0..4 {
            for (n, &(row, col)) in IF68.keys.concat().iter().enumerate() {
                keys[layer * SIZE + (usize::from(row) * 16 + usize::from(col)) * 2 + 1] = 4 + n as u8;
            }
        }
        let light = [44, 128, 204, 0, 255];
        Sim {
            keys,
            knob: [[0xaa, 0xa9]; 4],
            light,
            stored: light,
            writes: vec![],
            ignored: vec![],
            spill: None,
            refuses: None,
        }
    }

    impl Sim {
        fn same(&self, other: &Sim) -> bool {
            (&self.keys, self.knob, self.light, self.stored)
                == (&other.keys, other.knob, other.light, other.stored)
        }
    }

    impl Link for Sim {
        fn read(&mut self, what: Read) -> Result<Report> {
            let mut b = what.request();
            match b[0] {
                0x01 => b[2] = 12,
                0x02 => (),
                0x11 => b[1] = 4,
                0x12 => {
                    let at = usize::from(u16::from_be_bytes([b[1], b[2]]));
                    let len = usize::from(b[3]);
                    b[4..4 + len].copy_from_slice(&self.keys[at..at + len]);
                }
                0x14 => {
                    let code = self.knob[usize::from(b[1])][usize::from(b[3])];
                    b[4..6].copy_from_slice(&code.to_be_bytes());
                }
                0x08 => match b[2] {
                    1 => b[3] = (u16::from(self.light[1]) * 255 / MAX) as u8,
                    2 => b[3] = self.light[0],
                    3 => b[3] = self.light[2],
                    _ => b[3..5].copy_from_slice(&self.light[3..]),
                },
                _ => panic!(),
            }
            Ok(b)
        }

        fn write(&mut self, what: &Write) -> Result<()> {
            let b = what.bytes();
            self.writes.push(*b);
            if self.refuses == Some(b[0]) {
                let mut reply = *b;
                reply[0] = 0xff;
                return what.answer(&reply).unwrap();
            }
            if self.ignored.contains(&self.writes.len()) {
                return Ok(());
            }
            match b[0] {
                0x05 => {
                    let at = usize::from(b[1]) * SIZE + (usize::from(b[2]) * 16 + usize::from(b[3])) * 2;
                    self.keys[at..at + 2].copy_from_slice(&b[4..6]);
                    if let Some(at) = self.spill {
                        self.keys[at] = 0x29;
                    }
                }
                0x15 => {
                    assert_eq!(b[2], 0);
                    self.knob[usize::from(b[1])][usize::from(b[3])] = u16::from_be_bytes([b[4], b[5]]);
                }
                0x07 => {
                    assert_eq!(b[1], 3);
                    match b[2] {
                        // scale8 of QMK.
                        1 => self.light[1] = ((u16::from(b[3]) * (1 + MAX)) >> 8) as u8,
                        2 => self.light[0] = b[3],
                        3 => self.light[2] = b[3],
                        4 => self.light[3..].copy_from_slice(&b[3..5]),
                        _ => panic!(),
                    }
                }
                0x09 => {
                    assert_eq!(b[1..], [&[3][..], &[0; 30]].concat());
                    self.stored = self.light;
                }
                other => panic!("{other:#x} must never be sent"),
            }
            Ok(())
        }
    }

    const KEY: Spot = Spot::Key { layer: 0, row: 2, col: 0 };

    fn run(dev: &mut Sim, change: &Change, yes: bool) -> (std::result::Result<(), String>, Option<Value>, bool) {
        let (mut saved, mut asked) = (None, false);
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        let confirm = |_| {
            asked = true;
            Ok(yes)
        };
        let result = set(dev, &IF68, change, keep, confirm, |_| (), &mut vec![]);
        (result.map_err(|e| e.to_string()), saved, asked)
    }

    fn keys(keys: &[(Spot, u16)]) -> Change {
        Change { keys: keys.to_vec(), ..Change::default() }
    }

    #[test]
    fn keys_and_knob_are_kept_when_confirmed_and_can_be_restored() {
        let mut dev = sim();
        let change = keys(&[(KEY, 0x29), (Spot::Knob { layer: 1, clockwise: false }, 0xae)]);
        let (result, saved, asked) = run(&mut dev, &change, true);
        result.unwrap();
        assert!(asked && dev.knob[1] == [0xae, 0xa9] && dev.keys[2 * 32 + 1] == 0x29);
        assert_eq!(dev.writes.len(), 2, "no lighting was touched");
        assert!(run(&mut dev, &change, true).1.is_none() && dev.writes.len() == 2);
        let saved = saved.unwrap();
        restore(&mut dev, &IF68, &saved, |_| (), &mut vec![]).unwrap();
        assert!(dev.same(&sim()));
        let sent = dev.writes.len();
        restore(&mut dev, &IF68, &saved, |_| (), &mut vec![]).unwrap();
        assert_eq!(dev.writes.len(), sent);

        let mut dev = sim();
        let error = run(&mut dev, &change, false).0.unwrap_err();
        assert!(error.contains("not confirmed") && error.contains("back and verified"));
        assert!(dev.same(&sim()));
        // The Fn layers and the knob cannot stop typing.
        let change = keys(&[(Spot::Key { layer: 2, row: 2, col: 0 }, 0), (Spot::Knob { layer: 0, clockwise: true }, 0)]);
        assert!(!run(&mut sim(), &change, false).2);
    }

    #[test]
    fn lighting_is_stored_only_after_the_check() {
        // Every brightness works in spite of rounding, and undoes exactly.
        for brightness in 0..=255 {
            let mut dev = sim();
            let change = Change { effect: Some(1), brightness: Some(brightness), color: Some((9, 8)), ..Change::default() };
            let (result, saved, asked) = run(&mut dev, &change, false);
            result.unwrap_or_else(|e| panic!("{brightness}: {e}"));
            assert!(!asked && dev.stored == dev.light && dev.light[0] == 1 && dev.light[3..] == [9, 8]);
            restore(&mut dev, &IF68, &saved.unwrap(), |_| (), &mut vec![]).unwrap();
            assert!(dev.same(&sim()), "{brightness}");
        }
        // The effect write is ignored, so nothing may be stored.
        let mut dev = Sim { ignored: vec![1], ..sim() };
        let change = Change { effect: Some(1), speed: Some(5), ..Change::default() };
        let error = run(&mut dev, &change, false).0.unwrap_err();
        assert!(error.contains("in the lighting") && error.contains("back and verified"), "{error}");
        assert!(dev.same(&sim()) && dev.writes.iter().all(|b| b[0] != 9));
        // Storing fails, so the old lighting is put back and stored again.
        let mut dev = Sim { refuses: Some(9), ..sim() };
        assert!(run(&mut dev, &change, false).0.unwrap_err().contains(STUCK));
        assert_eq!(dev.light, sim().light);
    }

    #[test]
    fn side_effects_are_found_and_undone() {
        let mut dev = Sim { spill: Some(SIZE + 9), ..sim() };
        let error = run(&mut dev, &keys(&[(KEY, 0x29)]), true).0.unwrap_err();
        assert!(error.contains("in the keys") && error.contains(STUCK), "{error}");
        let mut dev = Sim { ignored: vec![1], ..sim() };
        let error = run(&mut dev, &keys(&[(KEY, 0x29)]), true).0.unwrap_err();
        assert!(error.contains("back and verified") && dev.same(&sim()));
    }

    #[test]
    fn refuses_before_any_write() {
        let key = |row, col| Spot::Key { layer: 0, row, col };
        for (spot, code) in [
            (key(2, 13), 4),     // Enter
            (key(4, 10), 4),     // Fn
            (key(2, 12), 4),     // not on this board
            (Spot::Key { layer: 4, row: 0, col: 0 }, 4),
            (Spot::Knob { layer: 4, clockwise: true }, 4),
            (KEY, 0x7c00),       // bootloader
            (KEY, 0x7e0a),       // reset
            (KEY, 0x7e14),
            (KEY, 0x7e15),
            (KEY, 0x7e16),
            (KEY, 0x5222),
        ] {
            let mut dev = sim();
            let (result, saved, _) = run(&mut dev, &keys(&[(spot, code)]), true);
            assert!(result.is_err() && saved.is_none() && dev.writes.is_empty(), "{spot:?} {code:x}");
        }
        assert!(run(&mut sim(), &Change { effect: Some(46), ..Change::default() }, true).0.is_err());
        let mut dev = sim();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(set(&mut dev, &IF68, &keys(&[(KEY, 0x29)]), full, |_| Ok(true), |_| (), &mut vec![]).is_err());
        assert!(dev.writes.is_empty());
    }

    #[test]
    fn a_key_that_could_not_be_put_back_is_left_alone() {
        let mut dev = sim();
        dev.keys[2 * 32..2 * 32 + 2].copy_from_slice(&[0x7c, 0]);
        let (result, saved, _) = run(&mut dev, &keys(&[(KEY, 0x29)]), true);
        assert!(result.is_err() && saved.is_none() && dev.writes.is_empty());
    }

    #[test]
    fn undo_never_settles_for_a_rounded_brightness() {
        let mut rounded = 0;
        for want in 0..=255 {
            let mut dev = sim();
            let mut to = read_lighting(&mut dev).unwrap();
            to.brightness = want;
            let exact = light(&mut dev, &mut to.clone(), true, &|_| ()).is_ok();
            light(&mut dev, &mut to, false, &|_| ()).unwrap();
            assert_eq!(exact, to.brightness == want, "{want}");
            rounded += u32::from(!exact);
        }
        assert!(rounded > 50);
    }

    #[test]
    fn a_reset_key_can_be_moved_away_and_put_back() {
        let mut dev = sim();
        let at = 2 * SIZE + (4 * 16 + 5) * 2;
        dev.keys[at..at + 2].copy_from_slice(&[0x7e, 0x0a]);
        let before = dev.clone();
        let spot = Spot::Key { layer: 2, row: 4, col: 5 };
        let saved = run(&mut dev, &keys(&[(spot, 0)]), true).1.unwrap();
        assert_eq!(dev.keys[at..at + 2], [0, 0]);
        restore(&mut dev, &IF68, &saved, |_| (), &mut vec![]).unwrap();
        assert!(dev.same(&before));
    }

    #[test]
    fn restore_accepts_only_its_own_files() {
        let good = run(&mut sim(), &keys(&[(KEY, 0x29)]), true).1.unwrap();
        let mut files = vec![json!({})];
        for (key, value) in [
            ("kind", json!("keymap_original")),
            ("keyboard", json!("GK68")),
            ("firmware", json!(7)),
            ("extra", json!(1)),
            ("knob", json!(null)),
            ("layers", json!([[1, 2]])),
        ] {
            let mut file = good.clone();
            file[key] = value;
            files.push(file);
        }
        // Enter, and a key that starts the bootloader.
        for (at, code) in [(2 * 16 + 13, 5), (2 * 16, 0x7c00)] {
            let mut file = good.clone();
            file["layers"][0][at] = json!(code);
            files.push(file);
        }
        for file in files {
            let mut dev = sim();
            assert!(restore(&mut dev, &IF68, &file, |_| (), &mut vec![]).is_err(), "{file}");
            assert!(dev.writes.is_empty());
        }
    }

    #[test]
    fn the_live_test_leaves_no_trace() {
        let go = |dev: &mut Sim| {
            let (mut out, mut saved) = (vec![], false);
            let keep = |_: &Value| {
                saved = true;
                Ok(())
            };
            let result = test(dev, &IF68, keep, |_| (), &mut out).map_err(|e| e.to_string());
            (result, String::from_utf8(out).unwrap(), saved)
        };
        let mut dev = sim();
        let (result, out, _) = go(&mut dev);
        result.unwrap();
        assert!(out.matches("Passed").count() == 4 && dev.same(&sim()));
        let kinds: Vec<u8> = dev.writes.iter().map(|b| b[0]).collect();
        assert_eq!(kinds, [7, 7, 5, 5, 0x15, 0x15, 9]);
        // Keys only on the last layer.
        assert!(dev.writes.iter().filter(|b| [5, 0x15].contains(&b[0])).all(|b| b[1] == 3));

        let mut dev = Sim { ignored: vec![3], ..sim() };
        let (result, out, _) = go(&mut dev);
        assert!(result.unwrap_err().contains("one key") && out.contains("FAILED") && dev.same(&sim()));
        let mut dev = Sim { refuses: Some(0x15), ..sim() };
        assert!(go(&mut dev).0.unwrap_err().contains("the knob") && dev.same(&sim()));
        let mut dev = Sim { ignored: vec![2, 3], ..sim() };
        assert!(go(&mut dev).0.unwrap_err().contains(STUCK));
        // Nothing to take away from the spare key.
        let mut dev = sim();
        let at = 3 * SIZE + (16 + 7) * 2;
        dev.keys[at..at + 2].fill(0);
        let (result, _, saved) = go(&mut dev);
        assert!(result.is_err() && !saved && dev.writes.is_empty());
    }

    #[test]
    fn phrases_avoid_changed_letters() {
        let mut old = read(&mut sim(), &IF68).unwrap();
        let mut new = old.clone();
        assert_eq!(must_type(&IF68, &old, &new).unwrap(), None);
        new.layers[1][0] = 0;
        old.layers[1][0] = 0x14;
        assert_eq!(must_type(&IF68, &old, &new).unwrap(), Some("keep it"));
        old.layers[0][1] = 0x2c;
        new.layers[0][1] = 0;
        assert_eq!(must_type(&IF68, &old, &new).unwrap(), Some("yes"));
    }

    #[test]
    fn old_keyboards_are_refused() {
        let old = read(&mut sim(), &IF68).unwrap();
        assert!(assignments(&IF68, &old, &old).is_ok());
        let error = assignments(&crate::ut472::UT472, &old, &old).err().unwrap();
        assert!(error.to_string().contains("yet"));
    }
}

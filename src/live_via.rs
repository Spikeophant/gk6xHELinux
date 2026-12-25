//! Changes VIA keyboards. Every change is read back with everything else the
//! keyboard can tell, and undone if anything is off. Lighting is only stored
//! for good after that check. Keys and the knob are stored at once.
use crate::Result;
use crate::decode::usage;
use crate::keymap::phrase_from;
use crate::live_keymap::STUCK;
use crate::via::{Board, Lighting, Link, Report, State, read, read_lighting};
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
        // Those of today are nothing on an old one, where `reset` and `never` have its own.
        let moved = match (spot, board.reset_at) {
            (Spot::Key { layer, row, col }, Some(at)) => code == board.reset && at != (layer, row, col),
            _ => false,
        };
        if moved || (0x7c00..=0x7c03).contains(&code) || board.never.contains(&code) {
            return Err(Error::other(format!("{} may not be assigned", board.name(code))));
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
            Spot::Knob { layer, clockwise } if layer < count && board.knob.is_some() => {
                Ok(Self::new(&[0x15, layer, 0, clockwise.into(), high, low]))
            }
            _ => Err(Error::other("This key may not be changed")),
        }
    }

    fn light(board: &Board, value: u8, data: &[u8]) -> Self {
        let head: &[u8] = if board.old { &[0x07, 0x7f + value] } else { &[0x07, 3, value] };
        Self::new(&[head, data].concat())
    }

    /// Stores the lighting as it is now.
    fn keep_lighting(board: &Board) -> Self {
        Self::new(if board.old { &[0x09] } else { &[0x09, 3] })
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
    if board.old {
        // Shift with a letter or symbol, media, Esc/Grave, lights but for speed, and the
        // mouse. Lights and speed are not stored together there.
        let shifted = 0x0204..=0x0238;
        let special = (0xa8..=0xbe).chain([0x5c16]).chain(0x5cc2..=0x5cca).chain(0xf0..=0xfc);
        return plain.chain(shifted).chain(special).collect();
    }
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
                return Err(Error::other(format!("{} may not be assigned", board.name(code))));
            }
            *place(&mut out, board, spot).ok_or_else(|| Error::other("No such key"))? = code;
        }
        if (self.effect, self.brightness, self.speed, self.color) != (None, None, None, None) {
            let light = out.lighting.as_mut().map_err(|e| Error::other(e.clone()))?;
            if board.old && self.speed.is_some_and(|speed| speed != light.speed) {
                return Err(Error::other("This keyboard cannot store the speed"));
            }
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
    for &((row, col), code) in board.proof {
        let at = usize::from(row) * usize::from(board.cols) + usize::from(col);
        if from.layers.first().and_then(|layer| layer.get(at)) != Some(&code) {
            return Err(Error::other(format!(
                "Row {}, key {} is not {}, so this keyboard may number its keys differently. Nothing was written",
                row + 1, col + 1, board.name(code)
            )));
        }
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

/// For rgblight of QMK 0.13. Rainbows ignore a new hue and breathing a new brightness,
/// so those are set while it shows a solid color. When off, only a second request
/// for an effect counts, since the first one only turns it on.
fn old_light(dev: &mut impl Link, board: &Board, to: &Lighting, pause: &impl Fn(Duration)) -> Result<()> {
    const SOLID: u8 = 1;
    let mut now = read_lighting(dev, board)?;
    let effect = |dev: &mut _, now: &mut Lighting, new: u8| -> Result<()> {
        for _ in 0..if now.effect == 0 { 2 } else { 1 } {
            Link::write(dev, &Write::light(board, 2, &[new]))?;
            pause(SETTLE);
        }
        now.effect = new;
        Ok(())
    };
    if (now.hue, now.saturation, now.brightness) != (to.hue, to.saturation, to.brightness) {
        if now.effect != SOLID {
            effect(dev, &mut now, SOLID)?;
        }
        dev.write(&Write::light(board, 4, &[to.hue, to.saturation]))?;
        dev.write(&Write::light(board, 1, &[to.brightness]))?;
    }
    if now.speed != to.speed {
        dev.write(&Write::light(board, 3, &[to.speed]))?;
    }
    if now.effect != to.effect {
        effect(dev, &mut now, to.effect)?;
    }
    pause(SETTLE);
    Ok(())
}

fn light(
    dev: &mut impl Link,
    board: &Board,
    to: &mut Lighting,
    exact: bool,
    pause: &impl Fn(Duration),
) -> Result<()> {
    if board.old {
        return old_light(dev, board, to, pause);
    }
    let now = read_lighting(dev, board)?;
    if now.effect != to.effect {
        dev.write(&Write::light(board, 2, &[to.effect]))?;
    }
    if now.speed != to.speed {
        dev.write(&Write::light(board, 3, &[to.speed]))?;
    }
    if (now.hue, now.saturation) != (to.hue, to.saturation) {
        dev.write(&Write::light(board, 4, &[to.hue, to.saturation]))?;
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
        dev.write(&Write::light(board, 1, &[n]))?;
        pause(SETTLE);
        let read = read_lighting(dev, board)?.brightness;
        if read == want {
            return Ok(());
        }
        got.push(read);
    }
    if exact || want.abs_diff(got[0]) > 3 {
        return Err(Error::other(format!("brightness reads {}, not {want}", got[0])));
    }
    dev.write(&Write::light(board, 1, &[want]))?;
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
            light(dev, board, lighting, exact, pause)?;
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
            dev.write(&Write::keep_lighting(board))?;
        }
        Ok(())
    });
    let Err(e) = result else {
        return Ok(());
    };
    let mut back = undo(dev, board, &old, &pause);
    if back.is_ok() && kept {
        back = dev.write(&Write::keep_lighting(board));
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
        .and_then(|()| dev.write(&Write::keep_lighting(board)))
        .map_err(|e| Error::other(format!("RESTORE NOT VERIFIED: {e}")))?;
    let _ = writeln!(out, "Restored   everything matches the backup");
    Ok(())
}

/// The first live use of each write. One step of speed, or of brightness on an old one,
/// then a key and a knob direction on the last layer, each put back before the next.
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
    let lighting = old.lighting.as_ref().map_err(|e| Error::other(e.clone()))?;
    let near = |n: u8| Some(if n == 0 { 1 } else { n - 1 });
    let mut steps = vec![
        if board.old {
            ("brightness", Change { brightness: near(lighting.brightness), ..Change::default() })
        } else {
            ("lighting speed", Change { speed: near(lighting.speed), ..Change::default() })
        },
        ("one key", Change { keys: vec![(Spot::Key { layer, row, col }, 0)], ..Change::default() }),
    ];
    if board.knob.is_some() {
        steps.push(("the knob", Change { keys: vec![(Spot::Knob { layer, clockwise: true }, 0)], ..Change::default() }));
    }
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
    match dev.write(&Write::keep_lighting(board)) {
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
            let mut to = read_lighting(&mut dev, &IF68).unwrap();
            to.brightness = want;
            let exact = light(&mut dev, &IF68, &mut to.clone(), true, &|_| ()).is_ok();
            light(&mut dev, &IF68, &mut to, false, &|_| ()).unwrap();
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

    use crate::ut472::UT472;

    /// A stock UT47.2, with lighting as in rgblight.c and via.c of QMK 0.13.
    #[derive(Clone, PartialEq, Debug)]
    struct Old {
        keys: Vec<u16>,
        on: bool,
        /// Mode, hue, saturation, brightness.
        light: [u8; 4],
        stored: (bool, [u8; 4]),
        writes: Vec<Report>,
        ignored: Vec<usize>,
    }

    fn old() -> Old {
        let mut keys = vec![1; 48 * 4];
        for (n, key) in keys[..26].iter_mut().enumerate() {
            *key = 4 + n as u16;
        }
        (keys[2 * 12 + 11], keys[3 * 12 + 4], keys[3 * 12 + 7]) = (0x5cd9, 0x5102, 0x5101);
        keys[48 + 36] = 0x5c00;
        let light = [7, 0, 255, 255];
        Old { keys, on: true, light, stored: (true, light), writes: vec![], ignored: vec![] }
    }

    impl Old {
        fn clean(&self) -> Old {
            Old { writes: vec![], ignored: vec![], ..self.clone() }
        }
        fn mode(&mut self, mode: u8) {
            if self.on {
                self.light[0] = mode.max(1);
            }
        }
        fn color(&mut self, [mut hue, saturation, mut value]: [u8; 3]) {
            if !self.on {
                return;
            }
            match self.light[0] {
                2..=5 => value = self.light[3],
                6..=14 => hue = self.light[1],
                _ => (),
            }
            self.light[1..].copy_from_slice(&[hue, saturation, value]);
        }
    }

    impl Link for Old {
        fn read(&mut self, what: Read) -> Result<Report> {
            let mut b = what.request();
            let [mode, hue, saturation, value] = self.light;
            match (b[0], b[1]) {
                (0x01, _) => b[2] = 9,
                (0x11, _) => b[1] = 4,
                (0x12, _) => {
                    let at = usize::from(u16::from_be_bytes([b[1], b[2]])) / 2;
                    for n in 0..usize::from(b[3]) / 2 {
                        b[4 + 2 * n..][..2].copy_from_slice(&self.keys[at + n].to_be_bytes());
                    }
                }
                (0x08, 0x80) => b[2] = value,
                (0x08, 0x81) => b[2] = if self.on { mode } else { 0 },
                (0x08, 0x82) => (),
                (0x08, 0x83) => b[2..4].copy_from_slice(&[hue, saturation]),
                other => panic!("{other:x?} is unknown to it"),
            }
            Ok(b)
        }

        fn write(&mut self, what: &Write) -> Result<()> {
            let b = *what.bytes();
            self.writes.push(b);
            if self.ignored.contains(&self.writes.len()) {
                return Ok(());
            }
            let [_, hue, saturation, value] = self.light;
            match (b[0], b[1]) {
                (0x05, layer) => {
                    let at = usize::from(layer) * 48 + usize::from(b[2]) * 12 + usize::from(b[3]);
                    self.keys[at] = u16::from_be_bytes([b[4], b[5]]);
                }
                (0x07, 0x80) => self.color([hue, saturation, b[2]]),
                (0x07, 0x81) => {
                    self.mode(b[2]);
                    self.on = b[2] != 0;
                }
                (0x07, 0x83) => self.color([b[2], b[3], value]),
                (0x09, 0) => self.stored = (self.on, self.light),
                other => panic!("{other:x?} must never be sent"),
            }
            Ok(())
        }
    }

    fn run_old(dev: &mut Old, change: &Change, yes: bool) -> (std::result::Result<(), String>, Option<Value>) {
        let mut saved = None;
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        let result = set(dev, &UT472, change, keep, |_| Ok(yes), |_| (), &mut vec![]);
        (result.map_err(|e| e.to_string()), saved)
    }

    #[test]
    fn an_old_keyboard_changes_between_all_effects_and_back() {
        for from in 0..35 {
            for to in 0..35 {
                let mut dev = old();
                dev.on = from != 0;
                // The mode it hides while it is off is lost, so that one starts as solid.
                dev.light = [from.max(1), 9, 100, 200];
                dev.stored = (dev.on, dev.light);
                let before = dev.clean();
                let change = Change { effect: Some(to), brightness: Some(50), color: Some((70, 80)), ..Change::default() };
                let (result, saved) = run_old(&mut dev, &change, true);
                result.unwrap_or_else(|e| panic!("{from} to {to}: {e}"));
                assert_eq!((dev.on, dev.light), (to != 0, [to.max(1), 70, 80, 50]), "{from} to {to}");
                assert_eq!(dev.stored, (dev.on, dev.light));
                restore(&mut dev, &UT472, &saved.unwrap(), |_| (), &mut vec![]).unwrap();
                assert_eq!(dev.clean(), before, "{to} back to {from}");
            }
        }
        let speed = Change { speed: Some(1), ..Change::default() };
        let mut dev = old();
        assert!(run_old(&mut dev, &speed, true).0.is_err() && dev.writes.is_empty());
        // An effect that does not come is undone and not stored.
        let mut dev = Old { ignored: vec![1], ..old() };
        assert!(run_old(&mut dev, &Change { effect: Some(24), ..Change::default() }, true).0.unwrap_err().contains("back and verified"));
        assert_eq!(dev.clean(), old());
    }

    #[test]
    fn the_bootloader_key_goes_away_and_only_back_there() {
        let boot = Spot::Key { layer: 1, row: 3, col: 0 };
        let mut dev = old();
        let (result, saved) = run_old(&mut dev, &keys(&[(boot, 1)]), true);
        result.unwrap();
        assert_eq!(dev.keys[84], 1);
        let saved = saved.unwrap();
        restore(&mut dev, &UT472, &saved, |_| (), &mut vec![]).unwrap();
        assert_eq!(dev.clean(), old());
        // Not from a file that has it somewhere else.
        let mut file = saved.clone();
        file["layers"][0][0] = json!(0x5c00);
        assert!(restore(&mut dev.clean(), &UT472, &file, |_| (), &mut vec![]).is_err());
    }

    #[test]
    fn an_old_keyboard_refuses_what_is_not_safe() {
        let q = Spot::Key { layer: 0, row: 0, col: 1 };
        let at = |layer, row, col| Spot::Key { layer, row, col };
        let mut cases = vec![(at(0, 3, 4), 4), (at(1, 3, 7), 4), (at(0, 2, 11), 4), (at(0, 3, 6), 4), (at(4, 0, 0), 4)];
        cases.push((Spot::Knob { layer: 0, clockwise: true }, 4));
        // Also what is safe with the numbers of today.
        cases.extend([0x5c00, 0x5c01, 0x5cde, 0x5cdf, 0x7c00, 0x7820, 0x5200, 0xc0].map(|code| (q, code)));
        for (spot, code) in cases {
            let mut dev = old();
            let (result, saved) = run_old(&mut dev, &keys(&[(spot, code)]), true);
            assert!(result.is_err() && saved.is_none() && dev.writes.is_empty(), "{spot:?} {code:x}");
        }
        // Shift/Enter as QMK 0.12 has it, so all numbers differ.
        let mut dev = old();
        dev.keys[2 * 12 + 11] = 0x5c9f;
        assert!(run_old(&mut dev, &keys(&[(q, 4)]), true).0.unwrap_err().contains("differently") && dev.writes.is_empty());
        assert!(test(&mut dev, &UT472, |_| Ok(()), |_| (), &mut vec![]).is_err() && dev.writes.is_empty());
        // All that can be picked has a name, and no choice is one of those.
        for code in choices(&UT472) {
            assert!(!UT472.name(code).starts_with("0x"), "{code:x}");
            assert!(Write::assign(&UT472, q, code).is_ok() && code != UT472.reset);
        }
        let mut dev = old();
        let error = run_old(&mut dev, &keys(&[(q, 4)]), false).0.unwrap_err();
        assert!(error.contains("not confirmed") && dev.clean() == old());
    }

    #[test]
    fn the_live_test_of_an_old_keyboard() {
        let mut dev = old();
        let mut out = vec![];
        test(&mut dev, &UT472, |_| Ok(()), |_| (), &mut out).unwrap();
        assert_eq!((String::from_utf8(out).unwrap().matches("Passed").count(), dev.clean()), (3, old()));
        let keys: Vec<_> = dev.writes.iter().filter(|b| b[0] == 5).map(|b| b[1..6].to_vec()).collect();
        // The key next to Tab's layer that does nothing, and back.
        assert_eq!(keys, [[3, 2, 5, 0, 0], [3, 2, 5, 0, 1]]);
    }
}

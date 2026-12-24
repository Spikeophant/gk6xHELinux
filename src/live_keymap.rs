//! Key writes. key_test uses the unused layer 3, key_set and key_restore layer 0,
//! fn_set and fn_restore the Fn maps, and fn_test one empty combo for Mac.
use crate::decode::{binding, position};
use crate::keymap::{FN_MAC, FN_WIN, FnFrame, KeyFrame, MAIN_LAYER, TEST_LAYER, action, phrase, target};
use crate::layout::{BASE, MAC};
use crate::live::{Port, SETTLE};
use crate::snapshot::{self, Header};
use crate::{Result, hex, identity, packet};
use serde_json::{Value, json};
use std::io::{Error, Write};
use std::time::Duration;

/// Every layer and bank, then both Fn maps, 512 bytes each.
pub(crate) type Maps = Vec<Vec<u8>>;

fn matrix_name(n: usize) -> String {
    snapshot::matrix_name(n as u8)
}

fn read_maps(dev: &mut impl Port) -> Result<Maps> {
    let mut all = vec![];
    for index in 0..18u8 {
        let mut data = vec![];
        for page in 0..8 {
            let header: Header = if index < 16 {
                [0x8a, index / 4, 255, page, index % 4]
            } else {
                [0x90, index - 16, 0, 255, page]
            };
            let reply = dev.query(header)?;
            if reply[..] == packet(header)?[1..] {
                return Err(Error::other("Keymap read returned its own request"));
            }
            data.extend_from_slice(&reply);
        }
        all.push(data);
    }
    Ok(all)
}

/// Starts the part of an error that means the old keys may not be back.
pub const STUCK: &str = "UNDO NOT VERIFIED";

/// Matrix slot and the four assignment bytes.
type Change = (usize, u32);

#[derive(Clone, Copy)]
pub(crate) enum Place {
    Layer(u8),
    Fn(u8),
}

impl Place {
    /// Index in Maps.
    fn index(self) -> usize {
        match self {
            Place::Layer(n) => usize::from(n) * 4,
            Place::Fn(os) => 16 + usize::from(os),
        }
    }

    fn check(self, i: usize, value: u32) -> Result<()> {
        match self {
            Place::Layer(n) => KeyFrame::new(n, i, value).map(|_| ()),
            Place::Fn(os) => FnFrame::new(os, i, value).map(|_| ()),
        }
    }
}

fn get(map: &[u8], i: usize) -> u32 {
    crate::decode::slot(map, i)
}

fn with(maps: &Maps, place: Place, changes: &[Change]) -> Maps {
    let mut out = maps.clone();
    for &(i, value) in changes {
        out[place.index()][i * 4..i * 4 + 4].copy_from_slice(&value.to_be_bytes());
    }
    out
}

/// Identity, active layer and two equal reads of every keymap.
pub(crate) fn preflight(dev: &mut impl Port, out: &mut impl Write) -> Result<(Value, Maps)> {
    let id = identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
    let active = dev.query([0x84, 0, 0, 0, 0])?;
    if active[0] != 0x84 || active[1] != 0 {
        return Err(Error::other("Layer 0 is not the active one. Nothing was written"));
    }
    let _ = writeln!(out, "Reading all keymaps twice");
    let original = read_maps(dev)?;
    if read_maps(dev)? != original {
        return Err(Error::other("Keymap reads disagree. Nothing was written"));
    }
    Ok((id, original))
}

fn record(id: &Value, maps: &Maps) -> Value {
    let maps = maps.iter().enumerate();
    let saved: serde_json::Map<String, Value> =
        maps.map(|(n, data)| (matrix_name(n), hex(data).into())).collect();
    json!({"kind": "keymap_original", "identity": id, "maps": saved})
}

fn undo(
    dev: &mut impl Port,
    place: Place,
    changes: &[Change],
    original: &Maps,
    pause: &impl Fn(Duration),
) -> Result<()> {
    let first = write_checked(dev, place, changes, original, pause);
    first.or_else(|_| write_checked(dev, place, changes, original, pause))
}

fn show(out: &mut impl Write, from: &Maps, place: Place, changes: &[Change]) {
    for &(i, value) in changes {
        let old = binding(get(&from[place.index()], i));
        let _ = writeln!(out, "  {:<14} {old} -> {}", position(i), binding(value));
    }
}

/// Assignments by matrix slot, as read from the keyboard.
#[derive(Clone, Debug)]
pub struct Keys {
    pub main: Vec<u32>,
    pub fn_win: Vec<u32>,
    pub fn_mac: Vec<u32>,
}

/// Read only. Same checks as before a write.
pub fn read_keys(dev: &mut impl Port) -> Result<Keys> {
    let (_, maps) = preflight(dev, &mut std::io::sink())?;
    let list = |n: usize| (0..128).map(|i| get(&maps[n], i)).collect();
    Ok(Keys { main: list(0), fn_win: list(16), fn_mac: list(17) })
}

pub fn key_set(
    dev: &mut impl Port,
    wanted: &[Change],
    save: impl FnOnce(&Value) -> Result<()>,
    confirm: impl FnOnce(&'static str) -> Result<bool>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let slots: Vec<usize> = wanted.iter().map(|c| c.0).collect();
    let phrase = phrase(&slots)?;
    let (id, original) = preflight(dev, out)?;
    let mut changes = wanted.to_vec();
    changes.retain(|&(i, value)| get(&original[0], i) != value);
    if changes.is_empty() {
        let _ = writeln!(out, "Already set. Nothing was written.");
        return Ok(());
    }
    let old: Vec<Change> = changes.iter().map(|&(i, _)| (i, get(&original[0], i))).collect();
    for &(i, value) in changes.iter().chain(&old) {
        KeyFrame::new(MAIN_LAYER, i, value).map_err(|_| {
            Error::other(format!("{} could not be put back. Nothing was written", position(i)))
        })?;
    }
    save(&record(&id, &original))?;
    show(out, &original, Place::Layer(MAIN_LAYER), &changes);
    let expected = with(&original, Place::Layer(MAIN_LAYER), &changes);
    let problem = match write_checked(dev, Place::Layer(MAIN_LAYER), &changes, &expected, &pause) {
        Err(e) => format!("Write not verified: {e}"),
        Ok(()) => {
            let _ = writeln!(out, "Verified   no other key on any layer changed");
            if matches!(confirm(phrase), Ok(true)) {
                let _ = writeln!(out, "Kept.");
                return Ok(());
            }
            "The phrase was not confirmed".into()
        }
    };
    Err(Error::other(match undo(dev, Place::Layer(MAIN_LAYER), &old, &original, &pause) {
        Ok(()) => format!("{problem}. The old keys are back and verified"),
        Err(e) => format!("{problem}. {STUCK}: {e}. Restore the saved keys"),
    }))
}

/// Fn combos cannot stop normal typing, so nothing has to be typed to keep
/// them. A failed check still puts the old ones back.
pub fn fn_set(
    dev: &mut impl Port,
    os: u8,
    wanted: &[Change],
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let place = Place::Fn(os);
    for &(i, value) in wanted {
        place.check(i, value)?;
    }
    let (id, original) = preflight(dev, out)?;
    let now = &original[place.index()];
    let changes: Vec<Change> = wanted.iter().copied().filter(|&(i, v)| get(now, i) != v).collect();
    if changes.is_empty() {
        let _ = writeln!(out, "Already set. Nothing was written.");
        return Ok(());
    }
    let old: Vec<Change> = changes.iter().map(|&(i, _)| (i, get(now, i))).collect();
    for &(i, value) in &old {
        place.check(i, value).map_err(|_| {
            Error::other(format!("Fn+{} could not be put back. Nothing was written", position(i)))
        })?;
    }
    save(&record(&id, &original))?;
    show(out, &original, place, &changes);
    let expected = with(&original, place, &changes);
    let Err(e) = write_checked(dev, place, &changes, &expected, &pause) else {
        let _ = writeln!(out, "Verified   no other key or combo changed");
        return Ok(());
    };
    Err(Error::other(match undo(dev, place, &old, &original, &pause) {
        Ok(()) => format!("Write not verified: {e}. The old combos are back and verified"),
        Err(undo) => {
            format!("Write not verified: {e}. {STUCK}: {undo}. Restore the saved combos")
        }
    }))
}

/// Layer 0 from a backup.
pub fn key_restore(
    dev: &mut impl Port,
    file: &Value,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    restore(dev, file, &[Place::Layer(MAIN_LAYER)], pause, out)
}

/// Both Fn maps from a backup.
pub fn fn_restore(
    dev: &mut impl Port,
    file: &Value,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    restore(dev, file, &[Place::Fn(FN_WIN), Place::Fn(FN_MAC)], pause, out)
}

fn restore(
    dev: &mut impl Port,
    file: &Value,
    places: &[Place],
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, now) = preflight(dev, out)?;
    let bad = |why: &str| Error::other(format!("Not a usable keymap backup: {why}"));
    if file["kind"] != "keymap_original" {
        return Err(bad("not saved by a key or Fn command"));
    }
    if file["identity"] != id {
        return Err(bad("saved from a different model or firmware"));
    }
    // Only some maps are restored, but the whole file must be intact.
    let mut saved: Maps = vec![];
    for n in 0..18 {
        let text = file["maps"][matrix_name(n)].as_str().unwrap_or_default();
        let byte = |i: usize| text.get(i..i + 2).and_then(|t| u8::from_str_radix(t, 16).ok());
        let data: Option<Vec<u8>> = (0..512).map(|i| byte(i * 2)).collect();
        saved.push(data.ok_or_else(|| bad("damaged keymap"))?);
    }
    if *file != record(&id, &saved) {
        return Err(bad("unexpected contents"));
    }
    let mut steps = vec![];
    for &place in places {
        let (from, to) = (&now[place.index()], &saved[place.index()]);
        let differs = (0..128).filter(|&i| get(from, i) != get(to, i));
        let changes: Vec<Change> = differs.map(|i| (i, get(to, i))).collect();
        for &(i, value) in &changes {
            if place.check(i, value).is_err() {
                return Err(bad("it differs in a key or action that may not be written"));
            }
        }
        if !changes.is_empty() {
            steps.push((place, changes));
        }
    }
    if steps.is_empty() {
        let _ = writeln!(out, "Already matches the saved keys. Nothing was written.");
        return Ok(());
    }
    let mut expected = now.clone();
    for (place, changes) in steps {
        show(out, &now, place, &changes);
        expected = with(&expected, place, &changes);
        undo(dev, place, &changes, &expected, &pause)
            .map_err(|e| Error::other(format!("RESTORE NOT VERIFIED: {e}")))?;
    }
    let _ = writeln!(out, "Restored   no other key on any layer changed");
    Ok(())
}

fn write_checked(
    dev: &mut impl Port,
    place: Place,
    changes: &[Change],
    expected: &Maps,
    pause: &impl Fn(Duration),
) -> Result<()> {
    // Every frame must be valid before the first one is sent.
    match place {
        Place::Layer(n) => {
            let frames: Result<Vec<_>> =
                changes.iter().map(|&(i, value)| KeyFrame::new(n, i, value)).collect();
            for frame in frames? {
                dev.write_key(&frame)?;
                pause(SETTLE);
            }
        }
        Place::Fn(os) => {
            let frames: Result<Vec<_>> =
                changes.iter().map(|&(i, value)| FnFrame::new(os, i, value)).collect();
            for frame in frames? {
                dev.write_fn(&frame)?;
                pause(SETTLE);
            }
        }
    }
    let got = read_maps(dev)?;
    let changed: Vec<_> = (0..18).filter(|&n| got[n] != expected[n]).map(matrix_name).collect();
    if changed.is_empty() {
        return Ok(());
    }
    Err(Error::other(format!("unexpected values in {}", changed.join(", "))))
}

pub fn key_test(
    dev: &mut impl Port,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (i, new) = (target("Caps Lock")?, action("Esc")?);
    let place = Place::Layer(TEST_LAYER);
    let (id, original) = preflight(dev, out)?;
    // On 2026-12-24 a write here copied all of layer 0 into layer 3.
    if original[0] != original[place.index()] {
        return Err(Error::other("This would copy your keys into layer 3. Nothing was written"));
    }
    let defaults: Vec<u8> = BASE.iter().flat_map(|v| v.to_be_bytes()).collect();
    if original[place.index()] != defaults {
        return Err(Error::other("Layer 3 is not at its defaults. Nothing was written"));
    }
    save(&record(&id, &original))?;
    there_and_back(dev, place, (i, new), &original, pause, "layer 3, Caps Lock", out)
}

/// The first use of the Fn write. Fn+A for Mac is empty and stays empty.
pub fn fn_test(
    dev: &mut impl Port,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (i, new) = (target("A")?, action("Esc")?);
    let place = Place::Fn(FN_MAC);
    let (id, original) = preflight(dev, out)?;
    if MAC[i] != 0 || get(&original[place.index()], i) != 0 {
        return Err(Error::other("Fn+A for Mac is not empty. Nothing was written"));
    }
    save(&record(&id, &original))?;
    there_and_back(dev, place, (i, new), &original, pause, "Mac Fn map, Fn+A", out)
}

/// The empty Mac Fn combo of fn_test. Not a layer: writing one key to a layer
/// that is not active copies the active one over it.
pub(crate) fn macro_spot(original: &Maps) -> Result<(Place, usize)> {
    let (place, i) = (Place::Fn(FN_MAC), target("A")?);
    if get(&original[place.index()], i) != 0 {
        return Err(Error::other("Fn+A for Mac is not empty. Nothing was written"));
    }
    Ok((place, i))
}

pub(crate) fn assign_macro(
    dev: &mut impl Port,
    (place, i): (Place, usize),
    slot: u8,
    original: &Maps,
    pause: &impl Fn(Duration),
) -> Result<()> {
    let expected = with(original, place, &[(i, crate::keymap::play(slot)?)]);
    match place {
        Place::Layer(_) => return Err(Error::other("Macros go on Fn combos only for now")),
        Place::Fn(os) => dev.write_fn(&FnFrame::play(os, i, slot)?)?,
    }
    pause(SETTLE);
    if read_maps(dev)? != expected {
        return Err(Error::other("the key did not take the macro"));
    }
    Ok(())
}

pub(crate) fn put_key_back(
    dev: &mut impl Port,
    (place, i): (Place, usize),
    original: &Maps,
    pause: &impl Fn(Duration),
) -> Result<()> {
    undo(dev, place, &[(i, get(&original[place.index()], i))], original, pause)
}

fn there_and_back(
    dev: &mut impl Port,
    place: Place,
    (i, new): Change,
    original: &Maps,
    pause: impl Fn(Duration),
    what: &str,
    out: &mut impl Write,
) -> Result<()> {
    let old = get(&original[place.index()], i);
    let expected = with(original, place, &[(i, new)]);
    let _ = writeln!(out, "Writing    {what} -> {}", binding(new));
    let changed = write_checked(dev, place, &[(i, new)], &expected, &pause);
    let _ = writeln!(out, "Undoing    {what} -> {}", binding(old));
    let undone = undo(dev, place, &[(i, old)], original, &pause);
    match (changed, undone) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(e), Ok(())) => Err(Error::other(format!(
            "Write not verified: {e}. The original keymaps are back and verified"
        ))),
        (first, Err(e)) => Err(Error::other(format!(
            "{STUCK}: {e}. The write itself {}",
            first.map_or_else(|e| format!("failed: {e}"), |()| "was verified".into())
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Page;
    use crate::layout::WIN;
    use crate::live_debounce::DebounceFrame;
    use crate::live_switch::SwitchFrame;
    use crate::rgb::Frame;
    use crate::theme::PictureFrame;

    #[derive(Clone)]
    struct Sim {
        maps: Maps,
        writes: Vec<u32>,
        /// Map and slot of each Fn write.
        fn_writes: Vec<(u8, u8)>,
        active: u8,
        ignore: bool,
        /// Map and byte that a write also changes, and whether the undo clears it.
        spill: Option<(usize, usize, bool)>,
        unstable: bool,
        wrong_model: bool,
    }

    fn sim() -> Sim {
        let bytes = |map: &[u32]| map.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
        let maps = (0..18).map(|n| match n {
            16 => bytes(&WIN),
            17 => bytes(&MAC),
            n if n % 4 == 0 => bytes(&BASE),
            _ => vec![0; 512],
        });
        Sim {
            maps: maps.collect(),
            writes: vec![],
            fn_writes: vec![],
            active: 0,
            ignore: false,
            spill: None,
            unstable: false,
            wrong_model: false,
        }
    }

    impl Sim {
        fn side_effect(&mut self, undo: bool) {
            if let Some((map, byte, clears)) = self.spill {
                self.maps[map][byte] = if undo && clears { 0 } else { 255 };
            }
        }
    }

    impl Port for Sim {
        fn query(&mut self, h: Header) -> Result<Page> {
            let mut page: Page = packet(h)?[1..].try_into().unwrap();
            let (n, p) = match h[0] {
                0x8f => {
                    let model = if self.wrong_model { 0x98 } else { 0x97 };
                    page[1..9].copy_from_slice(&[model, 11, 0, 0, 0, 0, 5, 4]);
                    return Ok(page);
                }
                0x84 => {
                    page[1] = self.active;
                    return Ok(page);
                }
                0x8a => (h[1] * 4 + h[4], h[3]),
                _ => (16 + h[1], h[4]),
            };
            if self.unstable {
                self.maps[0][0] = self.maps[0][0].wrapping_add(1);
            }
            let start = usize::from(p) * 64;
            Ok(self.maps[usize::from(n)][start..start + 64].try_into().unwrap())
        }
        fn write_rgb(&mut self, _: &Frame) -> Result<()> {
            panic!("key commands must not write RGB")
        }
        fn write_picture(&mut self, _: &PictureFrame) -> Result<()> {
            panic!("key commands must not write pictures")
        }
        fn write_debounce(&mut self, _: &DebounceFrame) -> Result<()> {
            panic!("key commands must not write debounce")
        }
        fn write_switch(&mut self, _: &SwitchFrame) -> Result<()> {
            panic!("key commands must not write switch types")
        }
        fn write_key(&mut self, frame: &KeyFrame) -> Result<()> {
            let b = frame.bytes();
            assert_eq!((b[0], &b[3..7]), (0x0a, &[0, 0, 1, 0][..]));
            if b[1] == 3 {
                assert_eq!(b[2], 3);
            }
            self.writes.push(u32::from_be_bytes(b[8..12].try_into().unwrap()));
            if !self.ignore {
                let at = usize::from(b[2]) * 4;
                self.maps[usize::from(b[1]) * 4][at..at + 4].copy_from_slice(&b[8..12]);
            }
            self.side_effect(b[10] == 0x39);
            Ok(())
        }
        fn write_fn(&mut self, frame: &FnFrame) -> Result<()> {
            let b = frame.bytes();
            assert_eq!((b[0], b[2], &b[4..7]), (0x10, 0, &[0, 0, 0][..]));
            self.fn_writes.push((b[1], b[3]));
            self.writes.push(u32::from_be_bytes(b[8..12].try_into().unwrap()));
            if !self.ignore {
                let at = usize::from(b[3]) * 4;
                self.maps[16 + usize::from(b[1])][at..at + 4].copy_from_slice(&b[8..12]);
            }
            self.side_effect(self.fn_writes.len() > 1);
            Ok(())
        }
    }

    fn run(dev: &mut Sim) -> (Result<()>, Option<Value>) {
        let mut saved = None;
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        (key_test(dev, keep, |_| (), &mut vec![]), saved)
    }

    const CAPS_ESC: Change = (3, 0x2900);
    const KNOB_PLAY: Change = (92, 0x0300_cd00);

    fn set(dev: &mut Sim, changes: &[Change], answer: Result<bool>) -> (Result<()>, Option<Value>) {
        let mut saved = None;
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        let result = key_set(dev, changes, keep, |_| answer, |_| (), &mut vec![]);
        (result, saved)
    }

    fn restore(dev: &mut Sim, file: &Value) -> Result<()> {
        key_restore(dev, file, |_| (), &mut vec![])
    }

    #[test]
    fn read_keys_takes_the_right_maps_and_never_writes() {
        let mut dev = sim();
        dev.maps[0][14] = 0x29;
        dev.maps[16][14] = 0x2a;
        dev.maps[17][14] = 0x2b;
        let keys = read_keys(&mut dev).unwrap();
        assert_eq!((keys.main[3], keys.fn_win[3], keys.fn_mac[3]), (0x2900, 0x2a00, 0x2b00));
        assert!(dev.writes.is_empty());
    }

    #[test]
    fn set_is_kept_only_when_confirmed_then_restored() {
        let mut dev = sim();
        let (result, saved) = set(&mut dev, &[CAPS_ESC, KNOB_PLAY], Ok(true));
        result.unwrap();
        assert_eq!((get(&dev.maps[0], 3), get(&dev.maps[0], 92)), (0x2900, 0x0300_cd00));
        assert_eq!(dev.maps[1..], sim().maps[1..]);
        assert!(set(&mut dev, &[CAPS_ESC], Ok(true)).1.is_none());
        assert_eq!(dev.writes.len(), 2);
        restore(&mut dev, &saved.clone().unwrap()).unwrap();
        restore(&mut dev, &saved.unwrap()).unwrap();
        assert_eq!((dev.writes.len(), &dev.maps), (4, &sim().maps));

        for answer in [Ok(false), Err(Error::other("no terminal"))] {
            let mut dev = sim();
            let error = set(&mut dev, &[CAPS_ESC, KNOB_PLAY], answer).0.unwrap_err().to_string();
            assert!(error.contains("not confirmed") && error.contains("back and verified"));
            assert_eq!((dev.writes.len(), &dev.maps), (4, &sim().maps));
        }
    }

    #[test]
    fn set_and_restore_report_side_effects() {
        let saved = set(&mut sim(), &[CAPS_ESC], Ok(true)).1.unwrap();
        for map in [0, 4, 16] {
            let mut dev = Sim { spill: Some((map, 0, true)), ..sim() };
            let error = set(&mut dev, &[CAPS_ESC], Ok(true)).0.unwrap_err().to_string();
            assert!(error.contains(&matrix_name(map)) && error.contains("back and verified"));
            let mut dev = Sim { spill: Some((map, 0, false)), ..sim() };
            let error = set(&mut dev, &[CAPS_ESC], Ok(true)).0.unwrap_err().to_string();
            assert!(error.contains("UNDO NOT VERIFIED"));
            let mut dev = Sim { spill: Some((map, 0, false)), ..sim() };
            dev.maps[0][14] = 0x29;
            assert!(restore(&mut dev, &saved).unwrap_err().to_string().contains("NOT VERIFIED"));
        }
    }

    #[test]
    fn set_refuses_before_any_write() {
        // Caps Lock holds a macro, which this tool could not put back.
        let mut macro_key = sim();
        macro_key.maps[0][12] = 9;
        for mut dev in [
            macro_key,
            Sim { active: 3, ..sim() },
            Sim { unstable: true, ..sim() },
            Sim { wrong_model: true, ..sim() },
        ] {
            let (result, saved) = set(&mut dev, &[CAPS_ESC], Ok(true));
            assert!(result.is_err() && saved.is_none() && dev.writes.is_empty());
        }
        let mut dev = sim();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(key_set(&mut dev, &[CAPS_ESC], full, |_| Ok(true), |_| (), &mut vec![]).is_err());
        assert!(dev.writes.is_empty());
        for bad in [(81, 0x2900), (65, 0x2900), (3, 0x0e00_0000)] {
            let mut dev = sim();
            assert!(set(&mut dev, &[CAPS_ESC, bad], Ok(true)).0.is_err());
            assert!(dev.writes.is_empty());
        }
    }

    #[test]
    fn restore_accepts_only_intact_backups() {
        let good = set(&mut sim(), &[CAPS_ESC], Ok(true)).1.unwrap();
        let mut files = vec![];
        for (key, value) in [
            ("kind", json!("rgb_original")),
            ("identity", json!(null)),
            ("extra", json!(1)),
            ("maps", json!({})),
        ] {
            let mut file = good.clone();
            file[key] = value;
            files.push(file);
        }
        // An Enter key saved as something else must not be written.
        let mut maps = sim().maps;
        maps[0][81 * 4 + 2] = 4;
        files.push(record(&good["identity"], &maps));
        for file in files {
            let mut dev = sim();
            dev.maps[0][14] = 0x29;
            let error = restore(&mut dev, &file).unwrap_err().to_string();
            assert!(error.contains("Not a usable") && dev.writes.is_empty());
        }
    }

    #[test]
    fn writes_once_and_puts_it_back() {
        let mut dev = sim();
        let (result, saved) = run(&mut dev);
        result.unwrap();
        assert_eq!(dev.writes, [0x2900, 0x3900]);
        assert_eq!(dev.maps, sim().maps);
        assert_eq!(saved.unwrap()["maps"].as_object().unwrap().len(), 18);
    }

    fn run_fn(dev: &mut Sim) -> (Result<()>, bool) {
        let mut saved = false;
        let keep = |_: &Value| {
            saved = true;
            Ok(())
        };
        (fn_test(dev, keep, |_| (), &mut vec![]), saved)
    }

    #[test]
    fn fn_test_writes_once_and_puts_it_back() {
        let mut dev = sim();
        let (result, saved) = run_fn(&mut dev);
        result.unwrap();
        assert!(saved);
        assert_eq!((&dev.writes[..], &dev.maps), (&[0x2900, 0][..], &sim().maps));
        assert_eq!(dev.fn_writes, [(1, 9), (1, 9)], "only Fn+A for Mac");
    }

    #[test]
    fn fn_test_reports_trouble_and_refuses_early() {
        // Layer 0, the other Fn map, and another key of the same map.
        for map in [0, 16, 17] {
            let mut dev = Sim { spill: Some((map, 0, true)), ..sim() };
            let error = run_fn(&mut dev).0.unwrap_err().to_string();
            assert!(error.contains(&matrix_name(map)) && error.contains("back and verified"));
            let mut dev = Sim { spill: Some((map, 0, false)), ..sim() };
            assert!(run_fn(&mut dev).0.unwrap_err().to_string().contains(STUCK));
        }
        let mut dev = Sim { ignore: true, ..sim() };
        assert!(run_fn(&mut dev).0.unwrap_err().to_string().contains("Write not verified"));
        let mut taken = sim();
        taken.maps[17][38] = 4;
        for mut dev in [taken, Sim { unstable: true, ..sim() }, Sim { wrong_model: true, ..sim() }] {
            let (result, saved) = run_fn(&mut dev);
            assert!(result.is_err() && !saved && dev.writes.is_empty());
        }
        let mut dev = sim();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(fn_test(&mut dev, full, |_| (), &mut vec![]).is_err());
        assert!(dev.writes.is_empty());
    }

    /// Fn+Up and Fn+Down as Page Up and Page Down, brightness moved to Fn+End.
    const COMBOS: [Change; 3] = [(82, 0x4b00), (83, 0x4e00), (87, 0x0d02_0100)];

    fn set_fn(dev: &mut Sim, os: u8, changes: &[Change]) -> (Result<()>, Option<Value>) {
        let mut saved = None;
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        (fn_set(dev, os, changes, keep, |_| (), &mut vec![]), saved)
    }

    #[test]
    fn fn_set_changes_one_map_and_restore_puts_it_back() {
        for os in [0, 1] {
            let mut dev = sim();
            let (result, saved) = set_fn(&mut dev, os, &COMBOS);
            result.unwrap();
            let mut expected = sim().maps;
            for (i, value) in COMBOS {
                expected[16 + usize::from(os)][i * 4..i * 4 + 4]
                    .copy_from_slice(&value.to_be_bytes());
            }
            assert_eq!(dev.maps, expected);
            assert!(set_fn(&mut dev, os, &COMBOS).1.is_none());
            assert_eq!(dev.writes.len(), 3);
            // A key changed since then is not part of an Fn restore.
            dev.maps[0][14] = 0x29;
            let saved = saved.unwrap();
            fn_restore(&mut dev, &saved, |_| (), &mut vec![]).unwrap();
            assert_eq!((&dev.maps[1..], dev.maps[0][14]), (&sim().maps[1..], 0x29));
            fn_restore(&mut dev, &saved, |_| (), &mut vec![]).unwrap();
            assert_eq!(dev.writes.len(), 6);
        }
    }

    #[test]
    fn fn_restore_covers_both_maps_at_once() {
        let mut dev = sim();
        let saved = set_fn(&mut dev, 0, &COMBOS).1.unwrap();
        set_fn(&mut dev, 1, &COMBOS).0.unwrap();
        fn_restore(&mut dev, &saved, |_| (), &mut vec![]).unwrap();
        assert_eq!(dev.maps, sim().maps);
    }

    #[test]
    fn fn_set_undoes_itself_and_refuses_early() {
        for map in [0, 4, 17] {
            let mut dev = Sim { spill: Some((map, 0, true)), ..sim() };
            let error = set_fn(&mut dev, 0, &COMBOS[..1]).0.unwrap_err().to_string();
            assert!(error.contains(&matrix_name(map)) && error.contains("back and verified"));
            assert_eq!(dev.maps, sim().maps);
            let mut dev = Sim { spill: Some((map, 1, false)), ..sim() };
            assert!(set_fn(&mut dev, 0, &COMBOS).0.is_err());
        }
        let mut dev = sim();
        dev.spill = Some((4, 0, false));
        dev.fn_writes = vec![];
        dev.maps[4][0] = 1;
        assert!(set_fn(&mut dev, 0, &COMBOS).0.unwrap_err().to_string().contains(STUCK));
        // Fn+Up holds a macro, which this tool could not put back.
        let mut macro_key = sim();
        macro_key.maps[16][82 * 4] = 9;
        for mut dev in [macro_key, Sim { unstable: true, ..sim() }, Sim { wrong_model: true, ..sim() }] {
            let (result, saved) = set_fn(&mut dev, 0, &COMBOS);
            assert!(result.is_err() && saved.is_none() && dev.writes.is_empty());
        }
        for bad in [(81, 0x2900), (65, 0x2900), (9, 0x0e00_0000)] {
            let mut dev = sim();
            assert!(set_fn(&mut dev, 0, &[COMBOS[0], bad]).0.is_err() && dev.writes.is_empty());
        }
        let mut dev = sim();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(fn_set(&mut dev, 0, &COMBOS, full, |_| (), &mut vec![]).is_err());
        assert!(dev.writes.is_empty());
    }

    #[test]
    fn side_effects_anywhere_are_reported() {
        // Another layer, a spare bank and both Fn maps. Byte 0 starts as 0.
        for map in [0, 1, 12, 16, 17] {
            let mut dev = Sim { spill: Some((map, 0, true)), ..sim() };
            let error = run(&mut dev).0.unwrap_err().to_string();
            assert!(error.contains(&matrix_name(map)) && error.contains("back and verified"));
            let mut dev = Sim { spill: Some((map, 0, false)), ..sim() };
            assert!(run(&mut dev).0.unwrap_err().to_string().contains("UNDO NOT VERIFIED"));
            assert_eq!(dev.writes, [0x2900, 0x3900, 0x3900]);
        }
        let mut dev = Sim { ignore: true, ..sim() };
        assert!(run(&mut dev).0.unwrap_err().to_string().contains("Write not verified"));
    }

    #[test]
    fn refuses_before_any_write() {
        let mut edited = sim();
        edited.maps[12][13] = 1;
        let mut both = edited.clone();
        both.maps[0] = both.maps[12].clone();
        let mut remapped = sim();
        remapped.maps[0][86 * 4 + 2] = 0x4a;
        for mut dev in [
            edited,
            both,
            remapped,
            Sim { active: 3, ..sim() },
            Sim { unstable: true, ..sim() },
            Sim { wrong_model: true, ..sim() },
        ] {
            let (result, saved) = run(&mut dev);
            assert!(result.is_err() && saved.is_none() && dev.writes.is_empty());
        }
        let mut dev = sim();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(key_test(&mut dev, full, |_| (), &mut vec![]).is_err());
        assert!(dev.writes.is_empty());
    }
}

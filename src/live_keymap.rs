//! Key writes. key_test uses the unused layer 3, key_set and key_restore layer 0.
use crate::decode::{binding, position};
use crate::keymap::{KeyFrame, MAIN_LAYER, TEST_LAYER, action, is_target, phrase, target};
use crate::layout::BASE;
use crate::live::{Port, SETTLE};
use crate::snapshot::{self, Header};
use crate::{Result, hex, identity, packet};
use serde_json::{Value, json};
use std::io::{Error, Write};
use std::time::Duration;

/// Every layer and bank, then both Fn maps, 512 bytes each.
type Maps = Vec<Vec<u8>>;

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

fn get(map: &[u8], i: usize) -> u32 {
    crate::decode::slot(map, i)
}

fn with(maps: &Maps, layer: u8, changes: &[Change]) -> Maps {
    let mut out = maps.clone();
    for &(i, value) in changes {
        out[usize::from(layer) * 4][i * 4..i * 4 + 4].copy_from_slice(&value.to_be_bytes());
    }
    out
}

/// Identity, active layer and two equal reads of every keymap.
fn preflight(dev: &mut impl Port, out: &mut impl Write) -> Result<(Value, Maps)> {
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
    layer: u8,
    changes: &[Change],
    original: &Maps,
    pause: &impl Fn(Duration),
) -> Result<()> {
    let first = write_checked(dev, layer, changes, original, pause);
    first.or_else(|_| write_checked(dev, layer, changes, original, pause))
}

fn show(out: &mut impl Write, from: &Maps, changes: &[Change]) {
    for &(i, value) in changes {
        let old = binding(get(&from[0], i));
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
    show(out, &original, &changes);
    let expected = with(&original, MAIN_LAYER, &changes);
    let problem = match write_checked(dev, MAIN_LAYER, &changes, &expected, &pause) {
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
    Err(Error::other(match undo(dev, MAIN_LAYER, &old, &original, &pause) {
        Ok(()) => format!("{problem}. The old keys are back and verified"),
        Err(e) => format!("{problem}. {STUCK}: {e}. Restore the saved keys"),
    }))
}

pub fn key_restore(
    dev: &mut impl Port,
    file: &Value,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, now) = preflight(dev, out)?;
    let bad = |why: &str| Error::other(format!("Not a usable keymap backup: {why}"));
    if file["kind"] != "keymap_original" {
        return Err(bad("not saved by key-set or key-test"));
    }
    if file["identity"] != id {
        return Err(bad("saved from a different model or firmware"));
    }
    // Only layer 0 is restored, but the whole file must be intact.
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
    let differs = (0..128).filter(|&i| get(&saved[0], i) != get(&now[0], i));
    let changes: Vec<Change> = differs.map(|i| (i, get(&saved[0], i))).collect();
    if changes.is_empty() {
        let _ = writeln!(out, "Layer 0 already matches the saved keys. Nothing was written.");
        return Ok(());
    }
    for &(i, value) in &changes {
        if !is_target(i) || KeyFrame::new(MAIN_LAYER, i, value).is_err() {
            return Err(bad("it differs in a key or action that may not be written"));
        }
    }
    show(out, &now, &changes);
    let expected = with(&now, MAIN_LAYER, &changes);
    undo(dev, MAIN_LAYER, &changes, &expected, &pause)
        .map_err(|e| Error::other(format!("RESTORE NOT VERIFIED: {e}")))?;
    let _ = writeln!(out, "Restored   no other key on any layer changed");
    Ok(())
}

fn write_checked(
    dev: &mut impl Port,
    layer: u8,
    changes: &[Change],
    expected: &Maps,
    pause: &impl Fn(Duration),
) -> Result<()> {
    let frames: Result<Vec<_>> =
        changes.iter().map(|&(i, value)| KeyFrame::new(layer, i, value)).collect();
    for frame in frames? {
        dev.write_key(&frame)?;
        pause(SETTLE);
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
    let (id, original) = preflight(dev, out)?;
    let map = usize::from(TEST_LAYER) * 4;
    let defaults: Vec<u8> = BASE.iter().flat_map(|v| v.to_be_bytes()).collect();
    if original[map] != defaults {
        return Err(Error::other("Layer 3 is not at its defaults. Nothing was written"));
    }
    save(&record(&id, &original))?;

    let expected = with(&original, TEST_LAYER, &[(i, new)]);
    let _ = writeln!(out, "Writing    layer 3, Caps Lock -> Esc");
    let changed = write_checked(dev, TEST_LAYER, &[(i, new)], &expected, &pause);
    let _ = writeln!(out, "Undoing    layer 3, Caps Lock -> Caps Lock");
    let undone = undo(dev, TEST_LAYER, &[(i, BASE[i])], &original, &pause);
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
    use crate::live_debounce::DebounceFrame;
    use crate::live_switch::SwitchFrame;
    use crate::rgb::Frame;
    use crate::theme::PictureFrame;

    #[derive(Clone)]
    struct Sim {
        maps: Maps,
        writes: Vec<u32>,
        active: u8,
        ignore: bool,
        /// Map and byte that a write also changes, and whether the undo clears it.
        spill: Option<(usize, usize, bool)>,
        unstable: bool,
        wrong_model: bool,
    }

    fn sim() -> Sim {
        let base: Vec<u8> = BASE.iter().flat_map(|v| v.to_be_bytes()).collect();
        let maps = (0..18).map(|n| if n < 16 && n % 4 != 0 { vec![0; 512] } else { base.clone() });
        Sim {
            maps: maps.collect(),
            writes: vec![],
            active: 0,
            ignore: false,
            spill: None,
            unstable: false,
            wrong_model: false,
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
            if let Some((map, byte, clears)) = self.spill {
                let undo = b[10] == 0x39;
                self.maps[map][byte] = if undo && clears { 0 } else { 255 };
            }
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
        for mut dev in [
            edited,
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

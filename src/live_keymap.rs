//! One supervised key write to the unused layer 3, undone straight away.
use crate::keymap::{KeyFrame, TEST_LAYER, action, target};
use crate::layout::BASE;
use crate::live::{Port, SETTLE};
use crate::snapshot::{self, Header};
use crate::{Result, hex, identity, packet};
use serde_json::{Value, json};
use std::io::{Error, Write};
use std::time::Duration;

const UNDO_ATTEMPTS: usize = 2;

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

fn write_checked(
    dev: &mut impl Port,
    i: usize,
    value: u32,
    expected: &Maps,
    pause: &impl Fn(Duration),
) -> Result<()> {
    dev.write_key(&KeyFrame::new(TEST_LAYER, i, value)?)?;
    pause(SETTLE);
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
    let map = usize::from(TEST_LAYER) * 4;
    let defaults: Vec<u8> = BASE.iter().flat_map(|v| v.to_be_bytes()).collect();
    if original[map] != defaults {
        return Err(Error::other("Layer 3 is not at its defaults. Nothing was written"));
    }
    let maps = original.iter().enumerate();
    let saved: serde_json::Map<String, Value> =
        maps.map(|(n, data)| (matrix_name(n), hex(data).into())).collect();
    save(&json!({"kind": "keymap_original", "identity": id, "maps": saved}))?;

    let mut expected = original.clone();
    expected[map][i * 4..i * 4 + 4].copy_from_slice(&new.to_be_bytes());
    let _ = writeln!(out, "Writing    layer 3, Caps Lock -> Esc");
    let changed = write_checked(dev, i, new, &expected, &pause);
    let _ = writeln!(out, "Undoing    layer 3, Caps Lock -> Caps Lock");
    let mut undone = Ok(());
    for _ in 0..UNDO_ATTEMPTS {
        undone = write_checked(dev, i, BASE[i], &original, &pause);
        if undone.is_ok() {
            break;
        }
    }
    match (changed, undone) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(e), Ok(())) => Err(Error::other(format!(
            "Write not verified: {e}. The original keymaps are back and verified"
        ))),
        (first, Err(e)) => Err(Error::other(format!(
            "UNDO NOT VERIFIED: {e}. The write itself {}",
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
            assert_eq!(b[..7], [0x0a, 3, 3, 0, 0, 1, 0]);
            self.writes.push(u32::from_be_bytes(b[8..12].try_into().unwrap()));
            if !self.ignore {
                self.maps[12][12..16].copy_from_slice(&b[8..12]);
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

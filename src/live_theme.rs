//! Stores a theme in custom picture slot 4 and puts the old one back.
//! Every write is preceded by a saved copy of all pictures and the lighting.
use crate::live::{Port, SETTLE, fields, preflight, record, write_checked};
use crate::rgb::{Changes, Frame, apply};
use crate::snapshot::parse_page;
use crate::theme::{Picture, SLOT, slot_frames};
use crate::{Page, Result, hex, packet};
use serde_json::Value;
use std::io::{Error, Write};
use std::time::Duration;

type Pictures = [Picture; 5];
/// Reads repeated after a transfer, in case the firmware is still storing it.
const READ_ATTEMPTS: usize = 3;
const RECHECK: Duration = Duration::from_millis(500);

fn read_pictures(dev: &mut impl Port) -> Result<Pictures> {
    let mut all = [[0; 384]; 5];
    for (slot, picture) in all.iter_mut().enumerate() {
        for (page, bytes) in picture.as_chunks_mut::<64>().0.iter_mut().enumerate() {
            let header = [0x8c, slot as u8, 255, page as u8, 0];
            *bytes = dev.query(header)?;
            if bytes[..] == packet(header)?[1..] {
                return Err(Error::other(format!("Picture {slot} read was echoed")));
            }
        }
    }
    Ok(all)
}

fn stable_pictures(dev: &mut impl Port) -> Result<Pictures> {
    let all = read_pictures(dev)?;
    if read_pictures(dev)? != all {
        return Err(Error::other("Picture reads disagree. Nothing was written"));
    }
    Ok(all)
}

/// Send all seven requests, then require slot 4 to match and the rest to be
/// exactly as before. Only the read is repeated, never the write.
fn write_picture(
    dev: &mut impl Port,
    before: &Pictures,
    picture: &Picture,
    pause: &impl Fn(Duration),
) -> Result<()> {
    let mut expected = *before;
    expected[SLOT] = *picture;
    for (page, frame) in slot_frames(picture)?.iter().enumerate() {
        dev.write_picture(frame)
            .map_err(|e| Error::other(format!("part {} of 7: {e}", page + 1)))?;
    }
    pause(SETTLE);
    let mut got = read_pictures(dev)?;
    for _ in 1..READ_ATTEMPTS {
        if got == expected {
            break;
        }
        pause(RECHECK);
        got = read_pictures(dev)?;
    }
    let wrong: Vec<_> = (0..5).filter(|&i| got[i] != expected[i]).collect();
    if !wrong.is_empty() {
        return Err(Error::other(format!("unexpected content in slots {wrong:?}")));
    }
    Ok(())
}

fn backup(id: &Value, rgb: &Page, restore: &Frame, pictures: &Pictures) -> Value {
    let mut out = record("theme_original", id, rgb, restore);
    out["pictures"] = pictures
        .iter()
        .map(|p| p.as_chunks::<64>().0.iter().map(|c| hex(c)).collect::<Vec<_>>())
        .collect();
    out
}

/// `changes` must select picture mode with slot 4 as its option.
pub fn theme_set(
    dev: &mut impl Port,
    picture: &Picture,
    changes: &Changes,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, rgb) = preflight(dev)?;
    let (now, mode) = fields(&rgb)?;
    let next = apply(now, mode, changes)?;
    if !shows_slot(&next) {
        return Err(Error::other("Lighting request does not show slot 4"));
    }
    if next[2] == 0 {
        return Err(Error::other("Brightness is 0. Add --brightness 1 to 4"));
    }
    let before = stable_pictures(dev)?;
    // Both must be sendable, or the old picture could not be put back.
    slot_frames(picture)?;
    slot_frames(&before[SLOT])?;
    if before[SLOT] == *picture && next == now {
        let _ = writeln!(out, "Already set. Nothing was written.");
        return Ok(());
    }
    save(&backup(&id, &rgb, &Frame::new(now)?, &before))?;

    if before[SLOT] != *picture {
        write_picture(dev, &before, picture, &pause).map_err(|e| {
            Error::other(format!("Picture not verified, lighting not switched: {e}"))
        })?;
        let _ = writeln!(out, "Verified   slot 4 stored, slots 0 to 3 unchanged");
    }
    if next != now {
        let mut expected = rgb;
        expected[1..8].copy_from_slice(&next);
        write_checked(dev, &Frame::new(next)?, &expected, &pause)
            .map_err(|e| Error::other(format!("Theme stored, lighting not verified: {e}")))?;
        let _ = writeln!(out, "Verified   lighting shows slot 4");
    }
    Ok(())
}

fn shows_slot(v: &[u8]) -> bool {
    v[0] == 13 && usize::from(v[3] >> 4) == SLOT
}

fn saved_theme(file: &Value, id: &Value) -> Result<(Page, Frame, Picture)> {
    let bad = |why: &str| Error::other(format!("Not a usable theme backup: {why}"));
    if file["kind"] != "theme_original" {
        return Err(bad("not saved by theme-set"));
    }
    if file["identity"] != *id {
        return Err(bad("saved from a different model or firmware"));
    }
    let rgb = parse_page(&file["rgb_reply"])?;
    if rgb[0] != 0x87 {
        return Err(bad("not an RGB reply"));
    }
    let frame = Frame::new(fields(&rgb)?.0)?;
    let mut pictures: Pictures = [[0; 384]; 5];
    for (slot, picture) in pictures.iter_mut().enumerate() {
        for (page, bytes) in picture.as_chunks_mut::<64>().0.iter_mut().enumerate() {
            *bytes = parse_page(&file["pictures"][slot][page])?;
        }
    }
    // Rebuilding the file from its contents catches edits and extra fields.
    if *file != backup(id, &rgb, &frame, &pictures) {
        return Err(bad("contents do not agree with each other"));
    }
    Ok((rgb, frame, pictures[SLOT]))
}

/// Put slot 4 back. The old lighting returns first, and only if slot 4 is on
/// display, so a different choice made since then is left alone.
pub fn theme_restore(
    dev: &mut impl Port,
    file: &Value,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, now) = preflight(dev)?;
    let (rgb, frame, picture) = saved_theme(file, &id)?;
    slot_frames(&picture)?;
    let before = stable_pictures(dev)?;
    if shows_slot(&now[1..8]) && now != rgb {
        write_checked(dev, &frame, &rgb, &pause).map_err(|e| {
            Error::other(format!("Lighting not verified, slot 4 not touched: {e}"))
        })?;
        let _ = writeln!(out, "Restored   previous lighting");
    } else {
        let _ = writeln!(out, "Lighting   left as it is");
    }
    if before[SLOT] == picture {
        let _ = writeln!(out, "Slot 4 already matches the saved picture.");
        return Ok(());
    }
    write_picture(dev, &before, &picture, &pause)
        .map_err(|e| Error::other(format!("Slot 4 restore not verified: {e}")))?;
    let _ = writeln!(out, "Restored   slot 4, slots 0 to 3 unchanged");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Header;
    use crate::live_debounce::DebounceFrame;
    use crate::live_switch::SwitchFrame;
    use crate::theme::PictureFrame;
    use serde_json::json;

    const RAIN: [u8; 7] = [6, 2, 4, 8, 150, 150, 150];
    const SHOWN: [u8; 7] = [13, 2, 4, 0x40, 0, 200, 200];

    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        Drop,
        Error,
        Neighbor,
    }

    struct Sim {
        rgb: [u8; 7],
        pictures: Pictures,
        /// Pages written, with 255 for an RGB write.
        log: Vec<u8>,
        fault: Option<(u8, Fault)>,
        /// Full reads that still see the old pictures after a transfer.
        slow: usize,
        old: Option<Pictures>,
        drift: bool,
        rgb_ignored: bool,
        model: u8,
    }

    fn sim(rgb: [u8; 7]) -> Sim {
        let mut pictures = [[0; 384]; 5];
        for (i, p) in pictures.iter_mut().enumerate() {
            p[3..9].fill(10 + i as u8);
        }
        Sim {
            rgb,
            pictures,
            log: vec![],
            fault: None,
            slow: 0,
            old: None,
            drift: false,
            rgb_ignored: false,
            model: 0x97,
        }
    }

    impl Port for Sim {
        fn query(&mut self, h: Header) -> Result<Page> {
            packet(h)?;
            let mut page = [0; 64];
            page[0] = h[0];
            match h[0] {
                0x8f => page[1..9].copy_from_slice(&[self.model, 11, 0, 0, 0, 0, 5, 4]),
                0x87 => page[1..8].copy_from_slice(&self.rgb),
                0x8c => {
                    let source = self.old.as_ref().unwrap_or(&self.pictures);
                    let start = usize::from(h[3]) * 64;
                    page.copy_from_slice(&source[usize::from(h[1])][start..start + 64]);
                    if h[1] == 4 && h[3] == 5 {
                        if self.drift {
                            self.pictures[0][9] ^= 1;
                        }
                        if self.slow > 0 {
                            self.slow -= 1;
                        }
                        if self.slow == 0 {
                            self.old = None;
                        }
                    }
                }
                _ => panic!("unexpected read"),
            }
            Ok(page)
        }

        fn write_rgb(&mut self, frame: &Frame) -> Result<()> {
            self.log.push(255);
            if !self.rgb_ignored {
                self.rgb = frame.bytes()[1..8].try_into().unwrap();
            }
            Ok(())
        }

        fn write_switch(&mut self, _: &SwitchFrame) -> Result<()> {
            panic!("theme commands must not write switch types");
        }

        fn write_debounce(&mut self, _: &DebounceFrame) -> Result<()> {
            panic!("theme commands must not write debounce");
        }

        fn write_picture(&mut self, frame: &PictureFrame) -> Result<()> {
            let b = frame.bytes();
            assert_eq!(b[..3], [0x0c, 4, 255]);
            assert_eq!(b[..8].iter().fold(0u8, |a, &x| a.wrapping_add(x)), 255);
            assert_eq!(b[5] == 1, b[3] == 6);
            self.log.push(b[3]);
            if b[3] == 0 && self.slow > 0 {
                self.old = Some(self.pictures);
            }
            let fault = self.fault.filter(|(p, _)| *p == b[3]).map(|(_, f)| f);
            match fault {
                Some(Fault::Drop) => return Ok(()),
                Some(Fault::Error) => return Err(Error::other("transfer failed")),
                Some(Fault::Neighbor) => self.pictures[3][0] ^= 1,
                None => (),
            }
            let (start, len) = (usize::from(b[3]) * 56, usize::from(b[4]));
            self.pictures[4][start..start + len].copy_from_slice(&b[8..8 + len]);
            Ok(())
        }
    }

    /// Nonzero in every page, black in the two slots that are never sent.
    fn theme() -> Picture {
        std::array::from_fn(|i| if i < 378 { (i % 250) as u8 + 1 } else { 0 })
    }

    fn set(dev: &mut Sim, extra: &[&str]) -> (Result<()>, Option<Value>) {
        let args: Vec<String> = ["--mode", "picture", "--option", "4"]
            .iter()
            .chain(extra)
            .map(|s| s.to_string())
            .collect();
        let changes = crate::rgb::parse(&args).unwrap();
        let mut saved = None;
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        let result = theme_set(dev, &theme(), &changes, keep, |_| (), &mut vec![]);
        (result, saved)
    }

    fn restore(dev: &mut Sim, file: &Value) -> Result<()> {
        theme_restore(dev, file, |_| (), &mut vec![])
    }

    #[test]
    fn set_then_restore_round_trip() {
        let mut dev = sim(RAIN);
        let before = dev.pictures;
        let (result, saved) = set(&mut dev, &[]);
        result.unwrap();
        // The lighting switches only after the whole picture is stored.
        assert_eq!(dev.log, [0, 1, 2, 3, 4, 5, 6, 255]);
        assert_eq!(dev.pictures[4], theme());
        assert_eq!(dev.pictures[..4], before[..4]);
        assert_eq!(dev.rgb, SHOWN);

        let mut again = saved.clone();
        assert!(again.take().is_some());
        dev.log.clear();
        let (result, second) = set(&mut dev, &[]);
        result.unwrap();
        assert!(second.is_none() && dev.log.is_empty());

        restore(&mut dev, &saved.unwrap()).unwrap();
        // The old lighting returns before the picture on display is replaced.
        assert_eq!(dev.log, [255, 0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(dev.pictures, before);
        assert_eq!(dev.rgb, RAIN);
    }

    #[test]
    fn restore_keeps_lighting_chosen_since() {
        let mut dev = sim(RAIN);
        let saved = set(&mut dev, &[]).1.unwrap();
        for other in [[1, 2, 3, 7, 9, 9, 9], [13, 2, 4, 0x20, 0, 200, 200]] {
            dev.pictures[4] = theme();
            dev.rgb = other;
            dev.log.clear();
            restore(&mut dev, &saved).unwrap();
            assert_eq!(dev.rgb, other);
            assert_eq!(dev.log, [0, 1, 2, 3, 4, 5, 6]);
        }
    }

    #[test]
    fn refuses_before_any_write() {
        let mut model = sim(RAIN);
        model.model = 0x98;
        let mut drift = sim(RAIN);
        drift.drift = true;
        // Bytes the vendor protocol cannot send could not be restored.
        let mut tail = sim(RAIN);
        tail.pictures[4][380] = 1;
        let dark = sim([6, 2, 0, 8, 1, 1, 1]);
        let off = sim([0, 4, 0, 7, 1, 1, 1]);
        for (i, mut dev) in [model, drift, tail, dark, off].into_iter().enumerate() {
            let (result, saved) = set(&mut dev, &[]);
            assert!(result.is_err(), "case {i}");
            assert!(saved.is_none() && dev.log.is_empty(), "case {i}");
        }
        let mut dev = sim([0, 4, 0, 7, 1, 1, 1]);
        set(&mut dev, &["--brightness", "3"]).0.unwrap();
        assert_eq!(dev.rgb[2], 3);

        let mut dev = sim(RAIN);
        let full = |_: &Value| Err(Error::other("disk full"));
        let args = ["--mode", "picture", "--option", "4"].map(String::from);
        let changes = crate::rgb::parse(&args).unwrap();
        assert!(theme_set(&mut dev, &theme(), &changes, full, |_| (), &mut vec![]).is_err());
        let wrong = crate::rgb::parse(&["--mode".into(), "picture".into()]).unwrap();
        let keep = |_: &Value| Ok(());
        assert!(theme_set(&mut dev, &theme(), &wrong, keep, |_| (), &mut vec![]).is_err());
        assert!(dev.log.is_empty());
    }

    #[test]
    fn failed_transfer_never_switches_lighting_and_can_be_restored() {
        for (page, fault, sent) in [
            (3, Fault::Drop, 7),
            (6, Fault::Drop, 7),
            (2, Fault::Error, 3),
            (5, Fault::Neighbor, 7),
        ] {
            let mut dev = sim(RAIN);
            let before = dev.pictures[4];
            dev.fault = Some((page, fault));
            let (result, saved) = set(&mut dev, &[]);
            let error = result.unwrap_err().to_string();
            assert!(error.contains("lighting not switched"), "{error}");
            assert_eq!(dev.log.len(), sent);
            assert_eq!(dev.rgb, RAIN);
            if fault == Fault::Neighbor {
                assert!(error.contains("slots [3]"), "{error}");
            }
            dev.fault = None;
            restore(&mut dev, &saved.unwrap()).unwrap();
            assert_eq!(dev.pictures[4], before);
        }
    }

    #[test]
    fn restore_leaves_the_picture_if_lighting_fails() {
        let mut dev = sim(RAIN);
        let saved = set(&mut dev, &[]).1.unwrap();
        dev.log.clear();
        dev.rgb_ignored = true;
        assert!(restore(&mut dev, &saved).is_err());
        assert_eq!(dev.log, [255]);
        assert_eq!(dev.pictures[4], theme());
    }

    #[test]
    fn slow_storage_is_reread_but_not_rewritten() {
        // Two reads happen before the transfer starts the delay.
        for (slow, ok) in [(2, true), (9, false)] {
            let mut dev = sim(RAIN);
            let mut started = false;
            dev.slow = 0;
            let changes =
                crate::rgb::parse(&["--mode", "picture", "--option", "4"].map(String::from))
                    .unwrap();
            // Arm the delay once the backup is saved, just before writing.
            let armed = std::cell::Cell::new(false);
            struct Armed<'a>(&'a mut Sim, &'a std::cell::Cell<bool>, &'a mut bool, usize);
            impl Port for Armed<'_> {
                fn query(&mut self, h: Header) -> Result<Page> {
                    self.0.query(h)
                }
                fn write_rgb(&mut self, f: &Frame) -> Result<()> {
                    self.0.write_rgb(f)
                }
                fn write_switch(&mut self, f: &SwitchFrame) -> Result<()> {
                    self.0.write_switch(f)
                }
                fn write_debounce(&mut self, f: &DebounceFrame) -> Result<()> {
                    self.0.write_debounce(f)
                }
                fn write_picture(&mut self, f: &PictureFrame) -> Result<()> {
                    if self.1.get() && !*self.2 {
                        *self.2 = true;
                        self.0.slow = self.3;
                    }
                    self.0.write_picture(f)
                }
            }
            let keep = |_: &Value| {
                armed.set(true);
                Ok(())
            };
            let mut port = Armed(&mut dev, &armed, &mut started, slow);
            let result = theme_set(&mut port, &theme(), &changes, keep, |_| (), &mut vec![]);
            assert_eq!(result.is_ok(), ok, "{result:?}");
            assert_eq!(dev.log.iter().filter(|&&p| p != 255).count(), 7);
        }
    }

    #[test]
    fn restore_accepts_only_intact_backups() {
        let good = set(&mut sim(RAIN), &[]).1.unwrap();
        let mut bad = vec![json!(null), json!({"schema_version": 2})];
        for (key, value) in [
            ("kind", json!("rgb_original")),
            ("identity", json!(null)),
            ("extra", json!(1)),
            ("restore_frame", json!("07")),
            ("rgb_reply", json!("87")),
            ("pictures", json!([])),
        ] {
            let mut file = good.clone();
            file[key] = value;
            bad.push(file);
        }
        let mut extra = good.clone();
        extra["pictures"][4].as_array_mut().unwrap().push(json!("00"));
        bad.push(extra);
        let mut tail = good.clone();
        tail["pictures"][4][5] = json!(format!("{}01", "00".repeat(63)));
        bad.push(tail);
        for file in &bad {
            let mut dev = sim(SHOWN);
            assert!(restore(&mut dev, file).is_err());
            assert!(dev.log.is_empty());
        }
    }
}

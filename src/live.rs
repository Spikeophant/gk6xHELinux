//! Main RGB writes. Picture writes are in live_theme.
//! Restore values come from a fresh read, or from a file saved here from one.
//! Snapshot files are never accepted.
use crate::decode::lights;
use crate::keymap::{FnFrame, KeyFrame};
use crate::live_debounce::DebounceFrame;
use crate::live_macro::MacroFrame;
use crate::live_options::OptionFrame;
use crate::live_profile::ProfileFrame;
use crate::live_switch::SwitchFrame;
use crate::rgb::{Changes, Frame, Lights, Mode, Paint, apply, current};
use crate::theme::PictureFrame;
use crate::snapshot::{Header, parse_page};
use crate::{Page, Result, hex, identity, packet};
use serde_json::{Value, json};
use std::io::{Error, Write};
use std::time::Duration;

const READ_RGB: Header = [0x87, 0, 0, 0, 0];
/// The vendor setter waits this long after each write.
pub const SETTLE: Duration = Duration::from_millis(100);
/// Time to see the change before it is undone.
const HOLD: Duration = Duration::from_secs(2);
const RESTORE_ATTEMPTS: usize = 2;

pub trait Port {
    fn query(&mut self, header: Header) -> Result<Page>;
    fn write_rgb(&mut self, frame: &Frame) -> Result<()>;
    fn write_picture(&mut self, frame: &PictureFrame) -> Result<()>;
    fn write_debounce(&mut self, frame: &DebounceFrame) -> Result<()>;
    fn write_switch(&mut self, frame: &SwitchFrame) -> Result<()>;
    /// Refused unless a port opts in, so test ports need no stub.
    fn write_key(&mut self, _: &KeyFrame) -> Result<()> {
        Err(Error::other("This port does not write keys"))
    }
    fn write_fn(&mut self, _: &FnFrame) -> Result<()> {
        Err(Error::other("This port does not write Fn combos"))
    }
    fn write_macro(&mut self, _: &MacroFrame) -> Result<()> {
        Err(Error::other("This port does not write macros"))
    }
    fn write_profile(&mut self, _: &ProfileFrame) -> Result<()> {
        Err(Error::other("This port does not switch profiles"))
    }
    fn write_option(&mut self, _: &OptionFrame) -> Result<()> {
        Err(Error::other("This port does not write options"))
    }
}

fn read_rgb(dev: &mut impl Port) -> Result<Page> {
    let page = dev.query(READ_RGB)?;
    if page[0] != READ_RGB[0] {
        return Err(Error::other("Unexpected reply to the RGB read"));
    }
    Ok(page)
}

/// Write, wait, read back. The whole reply must match, not only the new field.
pub fn write_checked(
    dev: &mut impl Port,
    frame: &Frame,
    expected: &Page,
    pause: &impl Fn(Duration),
) -> Result<()> {
    dev.write_rgb(frame)?;
    pause(SETTLE);
    let got = read_rgb(dev)?;
    if got != *expected {
        return Err(Error::other(format!(
            "Read back {}, expected {}",
            hex(&got[..9]),
            hex(&expected[..9])
        )));
    }
    Ok(())
}

/// Identity plus two equal RGB reads. Runs before every write.
pub fn preflight(dev: &mut impl Port) -> Result<(Value, Page)> {
    let id = identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
    let page = read_rgb(dev)?;
    if read_rgb(dev)? != page {
        return Err(Error::other("RGB reads disagree. Nothing was written"));
    }
    Ok((id, page))
}

pub fn fields(page: &Page) -> Result<([u8; 7], &'static Mode)> {
    current(page, *page == packet(READ_RGB)?[1..])
}

/// Read only. Same checks as before a write.
pub fn read_lights(dev: &mut impl Port) -> Result<Lights> {
    let (values, mode) = fields(&preflight(dev)?.1)?;
    Ok(Lights { values, mode })
}

pub fn record(kind: &str, id: &Value, page: &Page, restore: &Frame) -> Value {
    json!({
        "kind": kind,
        "identity": id,
        "rgb_reply": hex(page),
        "restore_frame": hex(restore.bytes()),
    })
}

/// Save the current setting, write the requested one once, and verify it.
/// A failure is reported and left alone, so the user decides what happens next.
pub fn rgb_set(
    dev: &mut impl Port,
    changes: &Changes,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, original) = preflight(dev)?;
    let (now, mode) = fields(&original)?;
    let next = apply(now, mode, changes)?;
    let _ = writeln!(out, "Current    {}", lights(&original, false));
    if next == now {
        let _ = writeln!(out, "Already set. Nothing was written.");
        return Ok(());
    }
    let mut expected = original;
    expected[1..8].copy_from_slice(&next);
    let frame = Frame::new(next)?;
    if let Some(note) = changes.color_note() {
        let _ = writeln!(out, "{note}");
    }
    save(&record("rgb_original", &id, &original, &Frame::new(now)?))?;
    write_checked(dev, &frame, &expected, &pause)
        .map_err(|e| Error::other(format!("Write not verified: {e}")))?;
    let _ = writeln!(out, "Verified   {}", lights(&expected, false));
    Ok(())
}

/// Store a color in every effect that takes one, checking each write.
/// The keyboard only shows the memory of the current effect, so the backup
/// covers that one alone. What the other effects held is lost.
pub fn paint_effects(
    dev: &mut impl Port,
    paint: Paint,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, original) = preflight(dev)?;
    let (now, mode) = fields(&original)?;
    let steps = paint.steps(now, mode)?;
    let restore = Frame::new(now)?;
    // Every frame must be valid before the first one is sent.
    let frames: Result<Vec<_>> = steps.iter().map(|&(v, _)| Frame::new(v)).collect();
    save(&record("rgb_original", &id, &original, &restore))?;
    for (n, (frame, (v, effect))) in frames?.iter().zip(&steps).enumerate() {
        let mut expected = original;
        expected[1..8].copy_from_slice(v);
        if let Err(e) = write_checked(dev, frame, &expected, &pause) {
            let back = match write_checked(dev, &restore, &original, &pause) {
                Ok(()) => "The effect you started with is back".into(),
                Err(e) => format!("The effect you started with is NOT back: {e}"),
            };
            return Err(Error::other(format!(
                "Stopped at {}, {n} of {} writes done: {e}. {back}",
                effect.name,
                steps.len()
            )));
        }
        if effect.color {
            let _ = writeln!(out, "Stored     {}", effect.name);
        }
    }
    let _ = writeln!(out, "Verified   each write, and back on {}", mode.name);
    Ok(())
}

/// Accepts only an intact file from rgb-set or rgb-test for this keyboard.
pub(crate) fn saved_setting(file: &Value, id: &Value) -> Result<(Page, Frame)> {
    let bad = |why: &str| Error::other(format!("Not a usable RGB backup: {why}"));
    let kind = file["kind"].as_str().unwrap_or_default();
    if !["rgb_original", "rgb_test_original"].contains(&kind) {
        return Err(bad("not saved by rgb-set or rgb-test"));
    }
    if file["identity"] != *id {
        return Err(bad("saved from a different model or firmware"));
    }
    let page = parse_page(&file["rgb_reply"])?;
    if page[0] != READ_RGB[0] {
        return Err(bad("not an RGB reply"));
    }
    let frame = Frame::new(fields(&page)?.0)?;
    // Rebuilding the file from its reply catches edits and extra fields.
    if *file != record(kind, id, &page, &frame) {
        return Err(bad("contents do not agree with each other"));
    }
    Ok((page, frame))
}

/// Write a saved setting back once and verify the whole reply.
pub fn rgb_restore(
    dev: &mut impl Port,
    file: &Value,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, now) = preflight(dev)?;
    let (saved, frame) = saved_setting(file, &id)?;
    let _ = writeln!(out, "Current    {}", lights(&now, false));
    if now == saved {
        let _ = writeln!(out, "Already matches the saved setting. Nothing was written.");
        return Ok(());
    }
    write_checked(dev, &frame, &saved, &pause)
        .map_err(|e| Error::other(format!("Restore not verified: {e}")))?;
    let _ = writeln!(out, "Restored   {}", lights(&saved, false));
    Ok(())
}

/// Lower brightness by one step, verify, then restore and verify.
/// After the first write is attempted, every path goes through the restore.
pub fn rgb_test(
    dev: &mut impl Port,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, original) = preflight(dev)?;
    let (fields, mode) = fields(&original)?;
    if mode.id == 0 || fields[2] == 0 {
        return Err(Error::other(
            "Lighting is off or at brightness 0. Turn it up first. Nothing was written",
        ));
    }
    let mut dimmed = fields;
    dimmed[2] -= 1;
    let mut expected = original;
    expected[3] = dimmed[2];
    let test = Frame::new(dimmed)?;
    let restore = Frame::new(fields)?;

    save(&record("rgb_test_original", &id, &original, &restore))?;

    // Output errors are ignored from here on. They must not skip the restore.
    let _ = writeln!(out, "Original   {}", lights(&original, false));
    let _ = writeln!(out, "Writing    {}", hex(&test.bytes()[..9]));
    let tested = write_checked(dev, &test, &expected, &pause);
    match &tested {
        Ok(()) => {
            let _ = writeln!(out, "Verified   {}", lights(&expected, false));
            let _ = writeln!(out, "Restoring in 2 seconds. Do not unplug the keyboard.");
            let _ = out.flush();
            pause(HOLD);
        }
        Err(e) => {
            let _ = writeln!(out, "FAILED     {e}. Restoring now.");
        }
    }

    let mut restored = Ok(());
    for attempt in 1..=RESTORE_ATTEMPTS {
        restored = write_checked(dev, &restore, &original, &pause);
        match &restored {
            Ok(()) => {
                let _ = writeln!(out, "Restored   attempt {attempt}, reply matches the original");
                break;
            }
            Err(e) => {
                let _ = writeln!(out, "Restore attempt {attempt} failed: {e}");
            }
        }
    }
    if let Err(e) = restored {
        return Err(Error::other(format!(
            "NOT RESTORED: {e}. Original setting: {}. Original frame: {}. \
             Set it with the keyboard's Fn lighting keys or the vendor app",
            lights(&original, false),
            hex(&restore.bytes()[..9])
        )));
    }
    tested.map_err(|e| Error::other(format!("Test write failed, original restored: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const NOW: [u8; 7] = [6, 2, 4, 8, 150, 150, 150];
    const DIM: [u8; 7] = [6, 2, 3, 8, 150, 150, 150];

    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        /// Transfer reports success, setting unchanged.
        Ignored,
        /// Setting changes, transfer reports an error.
        ErrorApplied,
        /// The read following this write fails.
        ReadBack,
        /// Another field changes as well.
        Corrupt,
    }

    #[derive(Default)]
    struct Sim {
        model: [u8; 2],
        rgb: [u8; 7],
        /// Change the setting after this many RGB reads.
        drift_after: Option<usize>,
        echo: bool,
        wrong_opcode: bool,
        faults: Vec<(usize, Fault)>,
        reads: usize,
        fail_read: bool,
        writes: Vec<[u8; 7]>,
    }

    fn sim(rgb: [u8; 7]) -> Sim {
        Sim {
            model: [0x97, 11],
            rgb,
            ..Sim::default()
        }
    }

    impl Port for Sim {
        fn query(&mut self, h: Header) -> Result<Page> {
            // Everything read must pass the production allowlist.
            packet(h)?;
            let mut page = [0; 64];
            page[0] = h[0];
            if h[0] == 0x8f {
                page[1..3].copy_from_slice(&self.model);
                page[7..9].copy_from_slice(&[5, 4]);
                return Ok(page);
            }
            assert_eq!(h, READ_RGB);
            if std::mem::take(&mut self.fail_read) {
                return Err(Error::other("read failed"));
            }
            if self.echo {
                page.copy_from_slice(&packet(h)?[1..]);
                return Ok(page);
            }
            if self.wrong_opcode {
                page[0] = 0x88;
            }
            page[1..8].copy_from_slice(&self.rgb);
            self.reads += 1;
            if self.drift_after == Some(self.reads) {
                self.rgb[4] ^= 1;
            }
            Ok(page)
        }

        fn write_picture(&mut self, _: &PictureFrame) -> Result<()> {
            panic!("RGB commands must not write pictures");
        }

        fn write_switch(&mut self, _: &SwitchFrame) -> Result<()> {
            panic!("RGB commands must not write switch types");
        }

        fn write_debounce(&mut self, _: &DebounceFrame) -> Result<()> {
            panic!("RGB commands must not write debounce");
        }

        fn write_rgb(&mut self, frame: &Frame) -> Result<()> {
            let b = frame.bytes();
            assert_eq!(b[0], 7);
            assert_eq!(b[..9].iter().fold(0u8, |a, &x| a.wrapping_add(x)), 255);
            assert!(b[9..].iter().all(|&x| x == 0));
            let fields: [u8; 7] = b[1..8].try_into().unwrap();
            self.writes.push(fields);
            let n = self.writes.len();
            let fault = self.faults.iter().find(|(i, _)| *i == n).map(|(_, f)| *f);
            if fault != Some(Fault::Ignored) {
                self.rgb = fields;
            }
            match fault {
                Some(Fault::ErrorApplied) => return Err(Error::other("transfer failed")),
                Some(Fault::ReadBack) => self.fail_read = true,
                Some(Fault::Corrupt) => self.rgb[6] ^= 1,
                _ => (),
            }
            Ok(())
        }
    }

    fn go(dev: &mut Sim) -> (Result<()>, String) {
        let mut out = vec![];
        let result = rgb_test(dev, |_| Ok(()), |_| (), &mut out);
        (result, String::from_utf8(out).unwrap())
    }

    fn paint(dev: &mut Sim) -> (Result<()>, Option<Value>) {
        let mut saved = None;
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        (paint_effects(dev, Paint::CyberPastel, keep, |_| (), &mut vec![]), saved)
    }

    #[test]
    fn paint_writes_each_effect_once_and_undo_covers_the_first() {
        let mut dev = sim(NOW);
        let (result, saved) = paint(&mut dev);
        result.unwrap();
        assert_eq!((dev.writes.len(), dev.rgb), (17, [6, 2, 4, 7, 0xff, 0x53, 0xf3]));
        rgb_restore(&mut dev, &saved.unwrap(), |_| (), &mut vec![]).unwrap();
        assert_eq!(dev.rgb, NOW);
        // From a picture, one more write brings the picture back.
        let picture = [13, 2, 4, 0x40, 0, 200, 200];
        let mut dev = sim(picture);
        paint(&mut dev).0.unwrap();
        assert_eq!((dev.writes.len(), dev.rgb), (18, picture));
    }

    #[test]
    fn paint_stops_at_the_first_problem_and_refuses_early() {
        for fault in [Fault::Ignored, Fault::ErrorApplied, Fault::ReadBack, Fault::Corrupt] {
            let mut dev = sim(NOW);
            dev.faults = vec![(5, fault)];
            let error = paint(&mut dev).0.unwrap_err().to_string();
            assert!(error.contains("4 of 17") && error.contains("with is back"), "{error}");
            assert_eq!((dev.writes.len(), dev.rgb), (6, NOW));
        }
        let mut dev = sim(NOW);
        dev.faults = vec![(5, Fault::Ignored), (6, Fault::Ignored)];
        assert!(paint(&mut dev).0.unwrap_err().to_string().contains("NOT back"));
        for mut dev in [
            sim([0, 4, 0, 7, 0, 0, 0]),
            sim([6, 2, 0, 8, 1, 1, 1]),
            Sim { model: [0x98, 11], ..sim(NOW) },
            Sim { drift_after: Some(1), ..sim(NOW) },
            Sim { echo: true, ..sim(NOW) },
        ] {
            let (result, saved) = paint(&mut dev);
            assert!(result.is_err() && saved.is_none() && dev.writes.is_empty());
        }
        let mut dev = sim(NOW);
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(paint_effects(&mut dev, Paint::Dazzle, full, |_| (), &mut vec![]).is_err());
        assert!(dev.writes.is_empty());
    }

    #[test]
    fn dims_verifies_and_restores() {
        let mut dev = sim(NOW);
        let (saved, waits) = (RefCell::new(None), RefCell::new(vec![]));
        let mut out = vec![];
        rgb_test(
            &mut dev,
            |v| {
                *saved.borrow_mut() = Some(v.clone());
                Ok(())
            },
            |d| waits.borrow_mut().push(d),
            &mut out,
        )
        .unwrap();
        assert_eq!(dev.writes, [DIM, NOW]);
        assert_eq!(dev.rgb, NOW);
        assert_eq!(*waits.borrow(), [SETTLE, HOLD, SETTLE]);
        let saved = saved.into_inner().unwrap();
        let text = saved["restore_frame"].as_str().unwrap();
        assert!(text.starts_with("07060204089696962200"));
        assert_eq!(text.len(), 128);
        assert!(saved["rgb_reply"].as_str().unwrap().starts_with("8706020408969696"));
    }

    #[test]
    fn other_fields_are_never_touched() {
        // A preset color keeps its exact flags, unlike the preview's encoding.
        for now in [[1, 2, 1, 5, 9, 8, 7], [4, 0, 2, 0x38, 0, 0, 0]] {
            let mut dev = sim(now);
            go(&mut dev).0.unwrap();
            let mut dim = now;
            dim[2] -= 1;
            assert_eq!(dev.writes, [dim, now]);
        }
    }

    #[test]
    fn refuses_before_any_write() {
        let mut cases = vec![
            sim([0, 2, 4, 7, 1, 2, 3]),
            sim([6, 2, 0, 8, 1, 2, 3]),
            sim([22, 2, 4, 8, 1, 2, 3]),
            sim([6, 2, 9, 8, 1, 2, 3]),
        ];
        let mut dev = sim(NOW);
        dev.model = [0x98, 11];
        cases.push(dev);
        let mut dev = sim(NOW);
        dev.drift_after = Some(1);
        cases.push(dev);
        let mut dev = sim(NOW);
        dev.echo = true;
        cases.push(dev);
        let mut dev = sim(NOW);
        dev.wrong_opcode = true;
        cases.push(dev);
        let mut dev = sim(NOW);
        dev.fail_read = true;
        cases.push(dev);
        for (i, dev) in cases.iter_mut().enumerate() {
            assert!(go(dev).0.is_err(), "case {i}");
            assert!(dev.writes.is_empty(), "case {i} wrote");
        }
    }

    #[test]
    fn unsaved_original_prevents_the_write() {
        let mut dev = sim(NOW);
        let save = |_: &Value| Err(Error::other("disk full"));
        assert!(rgb_test(&mut dev, save, |_| (), &mut vec![]).is_err());
        assert!(dev.writes.is_empty());
    }

    #[test]
    fn failed_test_write_still_restores() {
        for fault in [
            Fault::Ignored,
            Fault::ErrorApplied,
            Fault::ReadBack,
            Fault::Corrupt,
        ] {
            let mut dev = sim(NOW);
            dev.faults = vec![(1, fault)];
            let error = go(&mut dev).0.unwrap_err().to_string();
            assert!(error.contains("original restored"), "{error}");
            assert_eq!(dev.writes, [DIM, NOW]);
            assert_eq!(dev.rgb, NOW);
        }
    }

    #[test]
    fn restore_retries_once_then_reports() {
        let mut dev = sim(NOW);
        dev.faults = vec![(2, Fault::Ignored)];
        let (result, text) = go(&mut dev);
        result.unwrap();
        assert!(text.contains("Restore attempt 1 failed") && text.contains("attempt 2, reply"));
        assert_eq!(dev.writes, [DIM, NOW, NOW]);
        assert_eq!(dev.rgb, NOW);

        let mut dev = sim(NOW);
        dev.faults = vec![(2, Fault::Ignored), (3, Fault::Ignored)];
        let error = go(&mut dev).0.unwrap_err().to_string();
        assert!(error.contains("NOT RESTORED") && error.contains("070602040896969622"));
        assert_eq!(dev.writes.len(), 3);
    }

    fn set(dev: &mut Sim, line: &str) -> (Result<()>, Option<Value>, String) {
        let args: Vec<String> = line.split_whitespace().map(String::from).collect();
        let (mut saved, mut out) = (None, vec![]);
        let changes = crate::rgb::parse(&args).unwrap();
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        let result = rgb_set(dev, &changes, keep, |_| (), &mut out);
        (result, saved, String::from_utf8(out).unwrap())
    }

    fn restore(dev: &mut Sim, file: &Value) -> Result<()> {
        rgb_restore(dev, file, |_| (), &mut vec![])
    }

    #[test]
    fn set_writes_once_and_restore_undoes_it() {
        let purple = [1, 2, 4, 7, 0x43, 0x1d, 0xff];
        let mut dev = sim(NOW);
        let (result, saved, text) = set(&mut dev, "--mode steady --color 7850DC");
        result.unwrap();
        assert_eq!(dev.writes, [purple]);
        assert!(text.contains("Verified   Steady (1)"));
        let saved = saved.unwrap();
        restore(&mut dev, &saved).unwrap();
        assert_eq!(dev.writes, [purple, NOW]);
        assert_eq!(dev.rgb, NOW);
        // Repeating it finds nothing to do.
        restore(&mut dev, &saved).unwrap();
        assert_eq!(dev.writes.len(), 2);
    }

    #[test]
    fn set_without_a_change_does_not_write_or_save() {
        let mut dev = sim(NOW);
        let (result, saved, text) = set(&mut dev, "--brightness 4 --dazzle");
        result.unwrap();
        assert!(text.contains("Nothing was written"));
        assert!(saved.is_none() && dev.writes.is_empty());
    }

    #[test]
    fn set_refuses_before_any_write() {
        let mut wrong = sim(NOW);
        wrong.model = [0x98, 11];
        let mut drift = sim(NOW);
        drift.drift_after = Some(1);
        let mut echo = sim(NOW);
        echo.echo = true;
        for mut dev in [wrong, drift, echo, sim([22, 2, 4, 8, 1, 2, 3])] {
            let (result, saved, _) = set(&mut dev, "--mode steady");
            assert!(result.is_err());
            assert!(saved.is_none() && dev.writes.is_empty());
        }
        let mut dev = sim(NOW);
        let changes = crate::rgb::parse(&["--brightness".into(), "1".into()]).unwrap();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(rgb_set(&mut dev, &changes, full, |_| (), &mut vec![]).is_err());
        assert!(dev.writes.is_empty());
    }

    #[test]
    fn set_and_restore_report_failures_after_one_write() {
        for fault in [
            Fault::Ignored,
            Fault::ErrorApplied,
            Fault::ReadBack,
            Fault::Corrupt,
        ] {
            let mut dev = sim(NOW);
            dev.faults = vec![(1, fault)];
            let (result, saved, _) = set(&mut dev, "--brightness 1");
            assert!(result.unwrap_err().to_string().contains("not verified"));
            assert_eq!(dev.writes.len(), 1);

            let mut dev = sim(DIM);
            dev.faults = vec![(1, fault)];
            let error = restore(&mut dev, &saved.unwrap()).unwrap_err();
            assert!(error.to_string().contains("not verified"));
            assert_eq!(dev.writes.len(), 1);
        }
    }

    #[test]
    fn restore_accepts_only_intact_backups() {
        let good = set(&mut sim(NOW), "--brightness 1").1.unwrap();
        let mut older = good.clone();
        older["kind"] = json!("rgb_test_original");
        for file in [&good, &older] {
            // Also from a mode this tool cannot set, such as music.
            let mut dev = sim([22, 2, 4, 8, 1, 2, 3]);
            restore(&mut dev, file).unwrap();
            assert_eq!(dev.writes, [NOW]);
        }

        let reply = good["rgb_reply"].as_str().unwrap();
        let mut bad = vec![json!(null), json!([]), json!({"schema_version": 2})];
        for (key, value) in [
            ("kind", json!("snapshot")),
            ("identity", json!(null)),
            ("extra", json!(1)),
            ("restore_frame", json!("07")),
            ("rgb_reply", json!("87")),
            // Valid replies that disagree with the frame, or are out of range.
            ("rgb_reply", json!(reply.replacen("870602", "870502", 1))),
            ("rgb_reply", json!(reply.replacen("870602", "871602", 1))),
            ("rgb_reply", json!(reply.replacen("870602", "880602", 1))),
        ] {
            let mut file = good.clone();
            file[key] = value;
            bad.push(file);
        }
        for file in &bad {
            let mut dev = sim(DIM);
            assert!(restore(&mut dev, file).is_err(), "{file}");
            assert!(dev.writes.is_empty());
        }
    }

    #[test]
    fn broken_output_does_not_skip_the_restore() {
        struct Closed;
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> Result<usize> {
                Err(Error::other("closed pipe"))
            }
            fn flush(&mut self) -> Result<()> {
                Err(Error::other("closed pipe"))
            }
        }
        let mut dev = sim(NOW);
        rgb_test(&mut dev, |_| Ok(()), |_| (), &mut Closed).unwrap();
        assert_eq!(dev.rgb, NOW);
    }
}

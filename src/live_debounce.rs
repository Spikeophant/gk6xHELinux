//! Sets the debounce value and puts the old one back.
//! A reply of 0 is byte-identical to the request, so 0 is always provisional.
use crate::live::{Port, SETTLE};
use crate::snapshot::{Header, parse_page};
use crate::{Page, Result, hex, identity, packet};
use serde_json::{Value, json};
use std::io::{Error, Write};
use std::time::Duration;

const READ: Header = [0x86, 0, 0, 0, 0];
/// The vendor UI allows 1 to 10 on a related board. 0 is what this one reports.
pub const MAX: u8 = 10;

/// A range-checked 06 request. The private field makes `new` the only source.
pub struct DebounceFrame([u8; 64]);

impl DebounceFrame {
    pub fn new(value: u8) -> Result<Self> {
        if value > MAX {
            return Err(Error::other(format!("Debounce takes 0 to {MAX}")));
        }
        let mut out = [0; 64];
        out[..2].copy_from_slice(&[6, value]);
        out[7] = !out[..7].iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
        Ok(Self(out))
    }

    pub fn bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

pub fn parse_value(text: &str) -> Result<u8> {
    let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let value = text.parse().ok().filter(|&n| digits && n <= MAX);
    value.ok_or_else(|| Error::other(format!("Debounce takes 0 to {MAX}")))
}

/// The reply for a value: the request with byte 1 filled in, as observed for 89.
fn reply(value: u8) -> Result<Page> {
    let mut page: Page = packet(READ)?[1..].try_into().unwrap();
    page[1] = value;
    Ok(page)
}

fn value_of(page: &Page) -> Result<u8> {
    let value = page[1];
    if value > MAX || *page != reply(value)? {
        return Err(Error::other("Debounce reply is not in the documented form"));
    }
    Ok(value)
}

fn describe(value: u8) -> String {
    match value {
        0 => "0 (provisional, the reply matches the request)".into(),
        n => n.to_string(),
    }
}

fn preflight(dev: &mut impl Port) -> Result<(Value, u8)> {
    let id = identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
    let page = dev.query(READ)?;
    if dev.query(READ)? != page {
        return Err(Error::other("Debounce reads disagree. Nothing was written"));
    }
    Ok((id, value_of(&page)?))
}

/// Read only. Same checks as before a write.
pub fn read_debounce(dev: &mut impl Port) -> Result<u8> {
    Ok(preflight(dev)?.1)
}

fn write_checked(dev: &mut impl Port, value: u8, pause: impl Fn(Duration)) -> Result<()> {
    let frame = DebounceFrame::new(value)?;
    dev.write_debounce(&frame)?;
    pause(SETTLE);
    let got = value_of(&dev.query(READ)?)?;
    if got != value {
        return Err(Error::other(format!(
            "the keyboard reports {got}, not {value}. It may ignore this setting"
        )));
    }
    Ok(())
}

fn record(id: &Value, value: u8) -> Result<Value> {
    Ok(json!({
        "kind": "debounce_original",
        "identity": id,
        "debounce_reply": hex(&reply(value)?),
    }))
}

pub fn debounce_set(
    dev: &mut impl Port,
    value: u8,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, now) = preflight(dev)?;
    let _ = writeln!(out, "Current    {}", describe(now));
    if now == value {
        let _ = writeln!(out, "Already set. Nothing was written.");
        return Ok(());
    }
    DebounceFrame::new(value)?;
    save(&record(&id, now)?)?;
    write_checked(dev, value, pause)
        .map_err(|e| Error::other(format!("Write not verified: {e}")))?;
    let _ = writeln!(out, "Reports    {}", describe(value));
    let _ = writeln!(out, "Run  gk68 chatter 120  to see whether it has any effect.");
    Ok(())
}

pub fn debounce_restore(
    dev: &mut impl Port,
    file: &Value,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let (id, now) = preflight(dev)?;
    let bad = |why: &str| Error::other(format!("Not a usable debounce backup: {why}"));
    if file["kind"] != "debounce_original" {
        return Err(bad("not saved by debounce-set"));
    }
    if file["identity"] != id {
        return Err(bad("saved from a different model or firmware"));
    }
    let saved = value_of(&parse_page(&file["debounce_reply"])?)?;
    if *file != record(&id, saved)? {
        return Err(bad("unexpected contents"));
    }
    let _ = writeln!(out, "Current    {}", describe(now));
    if now == saved {
        let _ = writeln!(out, "Already matches the saved value. Nothing was written.");
        return Ok(());
    }
    write_checked(dev, saved, pause)
        .map_err(|e| Error::other(format!("Restore not verified: {e}")))?;
    let _ = writeln!(out, "Restored   {}", describe(saved));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live_switch::SwitchFrame;
    use crate::rgb::Frame;
    use crate::theme::PictureFrame;

    #[derive(Default)]
    struct Sim {
        value: u8,
        writes: Vec<u8>,
        ignore: bool,
        fail: bool,
        drift: bool,
        extra: u8,
        wrong_model: bool,
    }

    impl Port for Sim {
        fn query(&mut self, h: Header) -> Result<Page> {
            let mut page: Page = packet(h)?[1..].try_into().unwrap();
            if h[0] == 0x8f {
                let model = if self.wrong_model { 0x98 } else { 0x97 };
                page[1..9].copy_from_slice(&[model, 11, 0, 0, 0, 0, 5, 4]);
                return Ok(page);
            }
            assert_eq!(h, READ);
            page[1] = self.value;
            page[20] = self.extra;
            if self.drift {
                self.value += 1;
            }
            Ok(page)
        }
        fn write_rgb(&mut self, _: &Frame) -> Result<()> {
            panic!("debounce commands must not write RGB")
        }
        fn write_picture(&mut self, _: &PictureFrame) -> Result<()> {
            panic!("debounce commands must not write pictures")
        }
        fn write_switch(&mut self, _: &SwitchFrame) -> Result<()> {
            panic!("debounce commands must not write switch types");
        }

        fn write_debounce(&mut self, frame: &DebounceFrame) -> Result<()> {
            let b = frame.bytes();
            assert_eq!(b[0], 6);
            assert_eq!(b[..8].iter().fold(0u8, |a, &x| a.wrapping_add(x)), 255);
            assert!(b[2..7].iter().chain(&b[8..]).all(|&x| x == 0));
            self.writes.push(b[1]);
            if self.fail {
                return Err(Error::other("transfer failed"));
            }
            if !self.ignore {
                self.value = b[1];
            }
            Ok(())
        }
    }

    fn set(dev: &mut Sim, value: u8) -> (Result<()>, Option<Value>, String) {
        let (mut saved, mut out) = (None, vec![]);
        let keep = |v: &Value| {
            saved = Some(v.clone());
            Ok(())
        };
        let result = debounce_set(dev, value, keep, |_| (), &mut out);
        (result, saved, String::from_utf8(out).unwrap())
    }

    fn restore(dev: &mut Sim, file: &Value) -> Result<()> {
        debounce_restore(dev, file, |_| (), &mut vec![])
    }

    #[test]
    fn frame_and_values() {
        let f = DebounceFrame::new(5).unwrap();
        assert_eq!(f.bytes()[..8], [6, 5, 0, 0, 0, 0, 0, 0xf4]);
        assert!(DebounceFrame::new(11).is_err());
        assert!(packet([6, 5, 0, 0, 0]).is_err());
        assert_eq!(parse_value("10").unwrap(), 10);
        for bad in ["11", "-1", "+5", "", "5ms", "256"] {
            assert!(parse_value(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn set_and_restore_round_trip() {
        let mut dev = Sim::default();
        let (result, saved, text) = set(&mut dev, 5);
        result.unwrap();
        assert!(text.contains("Current    0 (provisional") && text.contains("Reports    5"));
        assert_eq!(dev.writes, [5]);
        let saved = saved.unwrap();
        // Same value again: nothing written or saved.
        assert!(set(&mut dev, 5).1.is_none());
        restore(&mut dev, &saved).unwrap();
        restore(&mut dev, &saved).unwrap();
        assert_eq!((dev.value, &dev.writes[..]), (0, &[5, 0][..]));
    }

    #[test]
    fn ignored_or_failed_writes_are_reported_once() {
        for (ignore, fail) in [(true, false), (false, true)] {
            let mut dev = Sim { ignore, fail, ..Sim::default() };
            let error = set(&mut dev, 5).0.unwrap_err().to_string();
            assert!(error.contains("not verified"));
            assert_eq!(error.contains("may ignore this setting"), ignore);
            assert_eq!(dev.writes, [5]);

            let saved = set(&mut Sim::default(), 5).1.unwrap();
            let mut dev = Sim { value: 5, ignore, fail, ..Sim::default() };
            assert!(restore(&mut dev, &saved).is_err());
            assert_eq!(dev.writes, [0]);
        }
    }

    #[test]
    fn refuses_before_any_write() {
        for mut dev in [
            Sim { wrong_model: true, ..Sim::default() },
            Sim { drift: true, ..Sim::default() },
            Sim { extra: 1, ..Sim::default() },
            Sim { value: 11, ..Sim::default() },
        ] {
            let (result, saved, _) = set(&mut dev, 5);
            assert!(result.is_err() && saved.is_none() && dev.writes.is_empty());
        }
        let mut dev = Sim::default();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(debounce_set(&mut dev, 5, full, |_| (), &mut vec![]).is_err());
        assert!(dev.writes.is_empty());
    }

    #[test]
    fn restore_accepts_only_intact_backups() {
        let good = set(&mut Sim::default(), 5).1.unwrap();
        for (key, value) in [
            ("kind", json!("rgb_original")),
            ("identity", json!(null)),
            ("extra", json!(1)),
            ("debounce_reply", json!("86")),
            ("debounce_reply", json!("00".repeat(64))),
        ] {
            let mut file = good.clone();
            file[key] = value;
            let mut dev = Sim { value: 5, ..Sim::default() };
            assert!(restore(&mut dev, &file).is_err(), "{key}");
            assert!(dev.writes.is_empty());
        }
    }
}

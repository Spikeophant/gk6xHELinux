//! One solid color while there is something to tell, then the lighting from
//! before. Two writes of 07 in all. What was there is kept in a file meanwhile,
//! so another run can put it back after a crash or an unplugged cable.
use crate::live::{Port, fields, preflight, record, saved_setting, write_checked};
use crate::rgb::{Frame, apply, parse};
use crate::snapshot::parse_page;
use crate::{Result, hex};
use serde_json::{Value, json};
use std::io::Error;
use std::time::Duration;

const KIND: &str = "rgb_alert";
const ATTEMPTS: usize = 2;

#[derive(Debug, PartialEq)]
pub enum Begun {
    Lit,
    /// The lighting is off, and stays off.
    Off,
    /// It looks like that already.
    Same,
}

#[derive(Debug, PartialEq)]
pub enum Ended {
    Back,
    /// Someone chose other lighting meanwhile. That stays.
    Changed,
}

/// Saves the lighting, then shows the color with the steady effect. If that
/// cannot be verified, the lighting from before is written again.
pub fn begin(
    dev: &mut impl Port,
    color: &str,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
) -> Result<Begun> {
    let (id, original) = preflight(dev)?;
    let (now, mode) = fields(&original)?;
    if mode.id == 0 || now[2] == 0 {
        return Ok(Begun::Off);
    }
    let changes = parse(&["--mode", "steady", "--color", color].map(String::from))?;
    let next = apply(now, mode, &changes)?;
    if next == now {
        return Ok(Begun::Same);
    }
    let mut shown = original;
    shown[1..8].copy_from_slice(&next);
    let (frame, undo) = (Frame::new(next)?, Frame::new(now)?);
    let before = record("rgb_original", &id, &original, &undo);
    save(&json!({ "kind": KIND, "before": before, "shown": hex(&shown) }))?;
    let Err(e) = write_checked(dev, &frame, &shown, &pause) else {
        return Ok(Begun::Lit);
    };
    let back = (0..ATTEMPTS).any(|_| write_checked(dev, &undo, &original, &pause).is_ok());
    let what = if back { "the lighting from before is back" } else { "NOT put back yet" };
    Err(Error::other(format!("The alert did not work, {what}: {e}")))
}

/// Puts back what `begin` saved, but only over the alert itself.
pub fn end(dev: &mut impl Port, file: &Value, pause: impl Fn(Duration)) -> Result<Ended> {
    let (id, now) = preflight(dev)?;
    if file["kind"] != KIND {
        return Err(Error::other("Not a file of an alert"));
    }
    let (original, frame) = saved_setting(&file["before"], &id)?;
    let shown = parse_page(&file["shown"])?;
    if now == original {
        return Ok(Ended::Back);
    }
    if now != shown {
        return Ok(Ended::Changed);
    }
    let mut last = Ok(());
    for _ in 0..ATTEMPTS {
        last = write_checked(dev, &frame, &original, &pause);
        if last.is_ok() {
            return Ok(Ended::Back);
        }
    }
    last.map(|()| Ended::Back)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Page;
    use crate::live_debounce::DebounceFrame;
    use crate::live_switch::SwitchFrame;
    use crate::snapshot::Header;
    use crate::snapshot::tests::fixture;
    use crate::theme::PictureFrame;

    const RAIN: [u8; 7] = [6, 2, 4, 7, 0xff, 0x53, 0xf3];
    const GREEN: [u8; 7] = [1, 2, 4, 7, 90, 255, 40];

    struct Sim {
        rgb: [u8; 7],
        writes: usize,
        /// Numbers of the writes that do nothing, from 1.
        ignored: Vec<usize>,
        other_model: bool,
    }

    fn sim(rgb: [u8; 7]) -> Sim {
        Sim { rgb, writes: 0, ignored: vec![], other_model: false }
    }

    impl Port for Sim {
        fn query(&mut self, h: Header) -> Result<Page> {
            assert!([0x8f, 0x87].contains(&h[0]), "only identity and lighting are read");
            let mut page = fixture(h)?;
            match h[0] {
                0x87 => page[1..8].copy_from_slice(&self.rgb),
                _ if self.other_model => page[1] ^= 1,
                _ => (),
            }
            Ok(page)
        }
        fn write_rgb(&mut self, frame: &Frame) -> Result<()> {
            self.writes += 1;
            if !self.ignored.contains(&self.writes) {
                self.rgb.copy_from_slice(&frame.bytes()[1..8]);
            }
            Ok(())
        }
        fn write_picture(&mut self, _: &PictureFrame) -> Result<()> {
            panic!("lighting only");
        }
        fn write_debounce(&mut self, _: &DebounceFrame) -> Result<()> {
            panic!("lighting only");
        }
        fn write_switch(&mut self, _: &SwitchFrame) -> Result<()> {
            panic!("lighting only");
        }
    }

    fn start(dev: &mut Sim) -> (Result<Begun>, Option<Value>) {
        let mut file = None;
        let keep = |v: &Value| {
            file = Some(v.clone());
            Ok(())
        };
        (begin(dev, "#50dc78", keep, |_| ()), file)
    }

    #[test]
    fn two_writes_and_everything_is_as_before() {
        // Raindrop, a stored picture, and the steady effect in another color.
        for before in [RAIN, [13, 2, 4, 0x40, 0, 200, 200], [1, 2, 3, 7, 1, 2, 3]] {
            let mut dev = sim(before);
            let (begun, file) = start(&mut dev);
            assert_eq!(begun.unwrap(), Begun::Lit);
            assert_eq!((dev.rgb[0], dev.rgb[2], dev.rgb[5]), (1, before[2], 255));
            let file = file.unwrap();
            assert_eq!(end(&mut dev, &file, |_| ()).unwrap(), Ended::Back);
            assert_eq!((dev.rgb, dev.writes), (before, 2));
            // Once more changes nothing.
            assert_eq!(end(&mut dev, &file, |_| ()).unwrap(), Ended::Back);
            assert_eq!(dev.writes, 2);
        }
    }

    #[test]
    fn lighting_chosen_meanwhile_stays() {
        let mut dev = sim(RAIN);
        let file = start(&mut dev).1.unwrap();
        dev.rgb = [4, 1, 2, 7, 9, 9, 9];
        assert_eq!(end(&mut dev, &file, |_| ()).unwrap(), Ended::Changed);
        assert_eq!((dev.rgb[0], dev.writes), (4, 1));
    }

    #[test]
    fn dark_boards_and_other_boards_are_left_alone() {
        for dark in [[0, 4, 0, 7, 1, 2, 3], [6, 2, 0, 7, 1, 2, 3]] {
            let mut dev = sim(dark);
            let (begun, file) = start(&mut dev);
            assert_eq!((begun.unwrap(), file, dev.writes), (Begun::Off, None, 0));
        }
        let file = start(&mut sim(RAIN)).1.unwrap();
        let mut dev = Sim { other_model: true, ..sim(RAIN) };
        assert!(start(&mut dev).0.is_err());
        assert!(end(&mut dev, &file, |_| ()).is_err());
        assert_eq!(dev.writes, 0);
        let mut dev = sim(RAIN);
        assert!(begin(&mut dev, "#50dc78", |_| Err(Error::other("disk full")), |_| ()).is_err());
        assert_eq!(dev.writes, 0);
    }

    #[test]
    fn a_failed_write_is_undone_or_reported() {
        let mut dev = Sim { ignored: vec![1], ..sim(RAIN) };
        let (begun, _) = start(&mut dev);
        assert!(begun.unwrap_err().to_string().contains("is back"));
        assert_eq!((dev.rgb, dev.writes), (RAIN, 2));
        // The first attempt to put it back does nothing.
        let mut dev = Sim { ignored: vec![2], ..sim(RAIN) };
        let file = start(&mut dev).1.unwrap();
        assert_eq!(end(&mut dev, &file, |_| ()).unwrap(), Ended::Back);
        assert_eq!((dev.rgb, dev.writes), (RAIN, 3));
        let mut dev = Sim { ignored: vec![2, 3], ..sim(RAIN) };
        let file = start(&mut dev).1.unwrap();
        assert!(end(&mut dev, &file, |_| ()).is_err());
    }

    #[test]
    fn a_changed_file_is_refused() {
        let mut dev = sim(RAIN);
        let good = start(&mut dev).1.unwrap();
        let mut frame = good.clone();
        frame["before"]["restore_frame"] = json!("07");
        let mut kind = good.clone();
        kind["kind"] = json!("rgb_original");
        for bad in [frame, kind, json!({})] {
            assert!(end(&mut dev, &bad, |_| ()).is_err());
        }
        assert_eq!(dev.writes, 1);
        assert_eq!(dev.rgb[..4], GREEN[..4]);
    }
}

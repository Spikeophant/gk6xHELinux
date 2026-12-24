//! Switching between the four onboard profiles, and the first live test of it.
//! A profile is one of the four layers. Shown as 1 to 4, sent as 0 to 3.
use crate::live::Port;
use crate::live_keymap::STUCK;
use crate::live_options::everything;
use crate::snapshot::Header;
use crate::{Page, Result, identity, packet};
use serde_json::{Value, json};
use std::io::{Error, Write};
use std::time::Duration;

const READ: Header = [0x84, 0, 0, 0, 0];
/// The vendor waits 200 ms after a switch.
const SETTLE: Duration = Duration::from_millis(500);
const ATTEMPTS: usize = 3;
const HOME: u8 = 0;
const TEST: u8 = 1;

/// A checked 04 request. The private field makes `new` the only source.
pub struct ProfileFrame([u8; 64]);

impl ProfileFrame {
    fn new(profile: u8) -> Result<Self> {
        if profile > 3 {
            return Err(Error::other("Profiles are 1 to 4"));
        }
        let mut out = [0; 64];
        out[..2].copy_from_slice(&[4, profile]);
        out[7] = !out[..7].iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
        Ok(Self(out))
    }

    pub fn bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

fn read_profile(dev: &mut impl Port) -> Result<u8> {
    let page = dev.query(READ)?;
    let mut plain: Page = packet(READ)?[1..].try_into().unwrap();
    plain[1] = page[1];
    if page != plain || page[1] > 3 {
        return Err(Error::other("Unexpected profile reply"));
    }
    Ok(page[1])
}

fn switch(dev: &mut impl Port, profile: u8, pause: &impl Fn(Duration)) -> Result<()> {
    dev.write_profile(&ProfileFrame::new(profile)?)?;
    pause(SETTLE);
    match read_profile(dev)? {
        got if got == profile => Ok(()),
        got => Err(Error::other(format!("the keyboard reports profile {}", got + 1))),
    }
}

fn go_home(dev: &mut impl Port, pause: &impl Fn(Duration)) -> Result<()> {
    let mut result = Ok(());
    for _ in 0..ATTEMPTS {
        result = switch(dev, HOME, pause);
        if result.is_ok() {
            break;
        }
    }
    result
}

/// Back to profile 1, for when the test was interrupted.
pub fn profile_home(
    dev: &mut impl Port,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
    if read_profile(dev)? == HOME {
        let _ = writeln!(out, "Already on profile 1. Nothing was written.");
        return Ok(());
    }
    go_home(dev, &pause)?;
    let _ = writeln!(out, "Back on profile 1.");
    Ok(())
}

fn differing<'a>(a: &'a Value, b: &Value) -> Vec<&'a str> {
    let groups = a.as_object().into_iter().flatten();
    groups.filter(|(name, old)| b[name.as_str()] != **old).map(|(name, _)| name.as_str()).collect()
}

/// Keymaps, macros and pictures are read by number, whatever the profile is.
/// Switching must not change them.
fn numbered(name: &str) -> bool {
    ["layer", "fn_", "macro", "picture"].iter().any(|prefix| name.starts_with(prefix))
}

/// Switches to profile 2, notes which settings differ there, and goes back.
/// Nothing is written to either profile.
pub fn profile_test(
    dev: &mut impl Port,
    save: impl FnOnce(&Value) -> Result<()>,
    pause: impl Fn(Duration),
    out: &mut impl Write,
) -> Result<()> {
    let id = identity(dev.query([0x8f, 0, 0, 0, 0])?)?;
    if read_profile(dev)? != HOME {
        return Err(Error::other("Not on profile 1. Nothing was written"));
    }
    let _ = writeln!(out, "Reading everything first. This takes about 20 seconds.");
    let before = everything(dev)?;
    let factory: Vec<Value> = crate::layout::BASE
        .chunks(16)
        .map(|page| crate::hex(&page.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>()).into())
        .collect();
    if before["layer1_bank0"] != Value::Array(factory) {
        return Err(Error::other("Profile 2 does not have the factory keys. Nothing was written"));
    }
    save(&json!({"kind": "profile_test_original", "identity": id, "reports": before}))?;

    let _ = writeln!(out, "Switching  to profile 2, factory keys. Reading everything there.");
    let there = switch(dev, TEST, &pause).and_then(|()| everything(dev));
    let _ = writeln!(out, "Switching  back to profile 1");
    // Always, even if the switch seemed not to work.
    if let Err(e) = go_home(dev, &pause) {
        let first = there.err().map_or(String::new(), |e| format!(" Before that: {e}."));
        return Err(Error::other(format!(
            "{STUCK}: {e}.{first} Run gk68 profile-home. If that fails, unplug the keyboard, \
             plug it back in and run it again"
        )));
    }
    let _ = writeln!(out, "Reading everything again to compare.");
    let after = everything(dev)?;
    let changed = differing(&before, &after);
    if !changed.is_empty() {
        return Err(Error::other(format!("CHANGED BY THE TEST: {}", changed.join(", "))));
    }
    let there = there.map_err(|e| {
        Error::other(format!("Profile 2 did not work: {e}. Profile 1 is back and unchanged"))
    })?;
    let differ = differing(&before, &there);
    if let Some(name) = differ.iter().find(|name| numbered(name)) {
        return Err(Error::other(format!(
            "{name} read differently on profile 2. Profile 1 is back and unchanged"
        )));
    }
    let own: Vec<&str> = differ.into_iter().filter(|&name| name != "profile").collect();
    let own = if own.is_empty() { "none seen".into() } else { own.join(", ") };
    let _ = writeln!(out, "Differs on profile 2, besides the keys: {own}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::BASE;
    use crate::live_debounce::DebounceFrame;
    use crate::live_switch::SwitchFrame;
    use crate::rgb::Frame;
    use crate::snapshot::tests::fixture;
    use crate::theme::PictureFrame;

    #[derive(Default)]
    struct Sim {
        profile: u8,
        writes: Vec<u8>,
        ignored: Vec<usize>,
        /// Debounce by profile.
        debounce: [u8; 4],
        /// Layer 1 does not hold the factory keys.
        edited: bool,
        /// Switching changes a stored key, seen from then on.
        copies: bool,
        /// Layers are read relative to the profile.
        shifts: bool,
        /// Reads fail on profile 2.
        breaks: bool,
        wrong_model: bool,
    }

    fn sim() -> Sim {
        Sim { debounce: [10, 0, 0, 0], ..Sim::default() }
    }

    impl Port for Sim {
        fn query(&mut self, h: Header) -> Result<Page> {
            if self.breaks && self.profile == 1 && h[0] == 0x91 {
                return Err(Error::other("read failed"));
            }
            let mut out = fixture(h)?;
            match h[0] {
                0x8f if self.wrong_model => out[1] = 0x98,
                0x84 => {
                    out = packet(h)?[1..].try_into().unwrap();
                    out[1] = self.profile;
                }
                0x86 => out[1] = self.debounce[usize::from(self.profile)],
                0x8a if h[4] == 0 => {
                    let start = usize::from(h[3]) * 16;
                    let keys = BASE[start..start + 16].iter().flat_map(|v| v.to_be_bytes());
                    out.copy_from_slice(&keys.collect::<Vec<_>>());
                    if h[3] == 0 {
                        out[1] = u8::from(self.edited && h[1] == 1)
                            + u8::from(self.copies && !self.writes.is_empty() && h[1] == 2)
                            + u8::from(self.shifts && self.profile == h[1] && h[1] != 0);
                    }
                }
                0x8a | 0x90 => out[10..15].copy_from_slice(&h),
                _ => (),
            }
            Ok(out)
        }
        fn write_profile(&mut self, frame: &ProfileFrame) -> Result<()> {
            let b = frame.bytes();
            assert_eq!(b[..8].iter().fold(0u8, |a, &x| a.wrapping_add(x)), 255);
            assert!(b[0] == 4 && b[2..7] == [0; 5] && b[8..].iter().all(|&x| x == 0));
            self.writes.push(b[1]);
            if !self.ignored.contains(&self.writes.len()) {
                self.profile = b[1];
            }
            Ok(())
        }
        fn write_rgb(&mut self, _: &Frame) -> Result<()> {
            panic!()
        }
        fn write_picture(&mut self, _: &PictureFrame) -> Result<()> {
            panic!()
        }
        fn write_debounce(&mut self, _: &DebounceFrame) -> Result<()> {
            panic!()
        }
        fn write_switch(&mut self, _: &SwitchFrame) -> Result<()> {
            panic!()
        }
    }

    fn test(dev: &mut Sim) -> (std::result::Result<(), String>, String, bool) {
        let (mut out, mut saved) = (vec![], false);
        let keep = |_: &Value| {
            saved = true;
            Ok(())
        };
        let result = profile_test(dev, keep, |_| (), &mut out).map_err(|e| e.to_string());
        (result, String::from_utf8(out).unwrap(), saved)
    }

    #[test]
    fn goes_there_and_back_and_names_what_differs() {
        let mut dev = sim();
        let (result, out, saved) = test(&mut dev);
        result.unwrap();
        assert_eq!((dev.profile, &dev.writes[..], saved), (0, &[1, 0][..], true));
        assert!(out.contains("besides the keys: debounce\n"), "{out}");
        let mut dev = Sim { debounce: [10; 4], ..sim() };
        assert!(test(&mut dev).1.contains("none seen"));
        assert!(ProfileFrame::new(4).is_err() && packet([4, 0, 0, 0, 0]).is_err());
    }

    #[test]
    fn always_comes_back_or_says_so() {
        for (mut dev, words) in [
            (Sim { ignored: vec![1], ..sim() }, "reports profile 1"),
            (Sim { breaks: true, ..sim() }, "read failed"),
            (Sim { shifts: true, ..sim() }, "layer1_bank0 read differently"),
            (Sim { copies: true, ..sim() }, "CHANGED BY THE TEST: layer2_bank0"),
        ] {
            let error = test(&mut dev).0.unwrap_err();
            assert!(error.contains(words) && dev.profile == 0, "{error}");
        }
        let mut dev = Sim { ignored: vec![2, 3], ..sim() };
        test(&mut dev).0.unwrap();
        assert_eq!(dev.writes, [1, 0, 0, 0]);

        let mut dev = Sim { ignored: vec![2, 3, 4], ..sim() };
        let error = test(&mut dev).0.unwrap_err();
        assert!(error.contains(STUCK) && error.contains("profile-home"));
        profile_home(&mut dev, |_| (), &mut vec![]).unwrap();
        assert_eq!(dev.profile, 0);
        let sent = dev.writes.len();
        profile_home(&mut dev, |_| (), &mut vec![]).unwrap();
        assert_eq!(dev.writes.len(), sent);
    }

    #[test]
    fn refuses_before_any_write() {
        for mut dev in [
            Sim { wrong_model: true, ..sim() },
            Sim { edited: true, ..sim() },
            Sim { profile: 2, ..sim() },
            Sim { profile: 9, ..sim() },
        ] {
            let (result, _, saved) = test(&mut dev);
            assert!(result.is_err() && !saved && dev.writes.is_empty());
        }
        let mut dev = sim();
        let full = |_: &Value| Err(Error::other("disk full"));
        assert!(profile_test(&mut dev, full, |_| (), &mut vec![]).is_err() && dev.writes.is_empty());
        let mut dev = Sim { wrong_model: true, profile: 1, ..sim() };
        assert!(profile_home(&mut dev, |_| (), &mut vec![]).is_err() && dev.writes.is_empty());
    }
}

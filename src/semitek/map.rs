//! Finds which light belongs to which key of the GK64. Rows are 22 lights apart, as
//! on most boards of the family (igoigoigoigo/GK61-RGB-Software, MIT). The ends of
//! the two lower rows differ from a GK61, so those are found by looking.
use super::keys::themed;
use super::light::{CYAN, DARK, LIGHTS, Picture, Port, with_lights};
use crate::Result;
use crate::theme::Theme;
use std::io::Write as Out;
use std::ops::RangeInclusive;
use std::time::Duration;

/// Expected keys, in reading order.
const EXPECTED: &[RangeInclusive<usize>] =
    &[0..=0, 2..=14, 22..=22, 24..=36, 44..=44, 46..=56, 58..=58, 66..=66, 68..=77, 88..=90];
/// Right Shift, Up and Delete are in the first, Space to Right in the second.
const OPEN: [RangeInclusive<usize>; 2] = [78..=87, 91..=109];
/// Easy to tell apart and to name. Repeats, but the keys are in order.
const CODE: [[u8; 3]; 6] =
    [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 170, 0], [255, 0, 255], [0, 255, 255]];
const RED: [u8; 3] = CODE[0];

fn expected() -> impl Iterator<Item = usize> {
    EXPECTED.iter().cloned().flatten()
}

fn is_open(light: usize) -> bool {
    OPEN.iter().any(|range| range.contains(&light))
}

/// Expected keys cyan, all that should have no key red, open ones dark.
fn check() -> Picture {
    let mut out = [RED; LIGHTS];
    (0..LIGHTS).filter(|&i| is_open(i)).for_each(|i| out[i] = [0; 3]);
    expected().for_each(|i| out[i] = CYAN);
    out
}

fn coded() -> Picture {
    let mut out = DARK;
    for range in OPEN {
        for (n, light) in range.enumerate() {
            out[light] = CODE[n % CODE.len()];
        }
    }
    out
}

pub fn find(dev: &mut impl Port, pause: impl Fn(Duration), out: &mut impl Out) -> Result<()> {
    with_lights(dev, pause, out, |lights, out| {
        writeln!(out, "1. 10 s: Every key cyan, and dark from right Shift and from Space on. Any red key?")?;
        lights.show(&check())?;
        lights.hold(Duration::from_secs(10))?;
        writeln!(out, "2. 20 s: Colors of  right Shift, Up, Delete  and  Space, Fn, Ctrl, Left, Down, Right?")?;
        lights.show(&coded())?;
        lights.hold(Duration::from_secs(20))?;
        writeln!(out, "3. A light walks along every row from left to right. Does it skip or jump?")?;
        for light in expected() {
            let mut one = DARK;
            one[light] = CYAN;
            lights.show(&one)?;
            lights.rest(Duration::from_millis(100));
        }
        Ok(())
    })
}

/// A theme on the whole keyboard.
pub fn theme(dev: &mut impl Port, theme: &Theme, pause: impl Fn(Duration), out: &mut impl Out) -> Result<()> {
    let picture = themed(theme);
    with_lights(dev, pause, out, |lights, out| {
        writeln!(out, "20 s of {}", theme.name())?;
        lights.show(&picture)?;
        lights.hold(Duration::from_secs(20))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_light_has_one_role() {
        let keys: Vec<_> = expected().collect();
        // 64 keys, 9 of them open.
        assert_eq!(keys.len(), 55);
        let found: Vec<_> = super::super::keys::keys().map(|k| k.0).collect();
        assert!(found.iter().all(|i| keys.contains(i) || is_open(*i)));
        assert!(keys.iter().all(|i| found.contains(i)));
        assert!(keys.is_sorted_by(|a, b| a < b) && !keys.iter().any(|&i| is_open(i)));
        let (check, coded) = (check(), coded());
        for light in 0..LIGHTS {
            let want = if keys.contains(&light) { CYAN } else if is_open(light) { [0; 3] } else { RED };
            assert_eq!(check[light], want, "{light}");
            assert_eq!(coded[light] != [0; 3], is_open(light), "{light}");
        }
        assert_eq!((coded[78], coded[80], coded[84], coded[91]), (CODE[0], CODE[2], CODE[0], CODE[0]));
    }
}

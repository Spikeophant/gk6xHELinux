//! Finds the number of each key: lights it, waits until it is pressed, and sees
//! which count went up. Stores nothing in the keyboard.
use super::counts::KEYS;
use super::keys::keys;
use super::light::{CYAN, DARK, Port, with_lights};
use crate::{Result, decode};
use std::io::{Error, Write as Out};
use std::time::Duration;

/// A look at the counts takes about 90 ms, plus this.
const PAUSE: Duration = Duration::from_millis(60);
/// About 3 minutes to begin, and 15 seconds for each key after that.
const FIRST: u32 = 1200;
const LATER: u32 = 100;
const DONE: [u8; 3] = [20, 8, 60];

/// The one count that differs, if it is only one.
fn changed(old: &[u32; KEYS], new: &[u32; KEYS]) -> Option<usize> {
    let mut all = (0..KEYS).filter(|&n| old[n] != new[n]);
    all.next().filter(|_| all.next().is_none())
}

pub fn learn(dev: &mut impl Port, pause: impl Fn(Duration), out: &mut impl Out) -> Result<()> {
    with_lights(dev, pause, out, |lights, out| {
        writeln!(out, "Press the key that is cyan, one after the other. A dim one is done")?;
        let mut picture = DARK;
        let mut found: Vec<usize> = vec![];
        let mut missed = 0;
        let mut old = lights.counts()?;
        for (light, key) in keys() {
            picture[light] = CYAN;
            lights.show(&picture)?;
            let mut number = None;
            for _ in 0..if found.is_empty() { FIRST } else { LATER } {
                let new = lights.counts()?;
                // Not one again that was pressed for an earlier light.
                number = changed(&old, &new).filter(|n| !found.contains(n));
                old = new;
                if number.is_some() {
                    break;
                }
                lights.rest(PAUSE);
            }
            let name = decode::binding(key);
            match number {
                Some(number) => {
                    writeln!(out, "light {light:3}  key {number:3}  {name}")?;
                    found.push(number);
                    missed = 0;
                    picture[light] = DONE;
                }
                None => {
                    writeln!(out, "light {light:3}  no press  {name}")?;
                    missed += 1;
                    picture[light] = [0; 3];
                }
            }
            if missed == 3 || found.is_empty() {
                return Err(Error::other("No key was pressed for a while"));
            }
        }
        writeln!(out, "Found {} of 64", found.len())
    })
}

#[cfg(test)]
mod tests {
    use super::super::light::{Picture, Write};
    use super::super::{Link, Read, crc, packet_crc};
    use super::*;
    use crate::Page;

    /// Someone who presses what is cyan, except the lights in `ignores`.
    struct Player {
        lights: Picture,
        counts: [u32; KEYS],
        ignores: std::ops::Range<usize>,
        sent: Vec<Write>,
    }

    fn sealed(mut page: Page) -> Page {
        let sum = packet_crc(&page);
        page[6..8].copy_from_slice(&sum);
        page
    }

    impl Link for Player {
        fn read(&mut self, what: Read) -> Result<Page> {
            let mut page = what.request();
            match what {
                Read::Firmware => {
                    page[2] = 1;
                    page[8..14].copy_from_slice(&[0x10, 0x64, 0x20, 0x90, 5, 1]);
                }
                Read::Model => {
                    page[2] = 1;
                    page[8..14].copy_from_slice(&[9, 0, 0x26, 0x27, 0xff, 0xff]);
                    let sum = crc(&page[8..14]).to_le_bytes();
                    page[14..16].copy_from_slice(&sum);
                }
                Read::Counts { part } => {
                    if part == 0 && let Some(at) = self.lights.iter().position(|c| *c == CYAN) {
                        // Numbers run backwards here, to tell them from lights.
                        let order = keys().position(|(light, _)| light == at).unwrap();
                        if !self.ignores.contains(&order) {
                            self.counts[127 - order] += 1;
                        }
                    }
                    let first = usize::from(part) * 14;
                    for (four, count) in page[8..].chunks_exact_mut(4).zip(self.counts.iter().skip(first)) {
                        four.copy_from_slice(&count.to_le_bytes());
                    }
                }
            }
            Ok(sealed(page))
        }
    }

    impl Port for Player {
        fn write(&mut self, what: Write) -> Result<Page> {
            self.sent.push(what);
            if let Write::Light { part, colors } = what {
                let first = usize::from(part) * 14;
                self.lights.iter_mut().skip(first).zip(colors).for_each(|(light, color)| *light = color);
            }
            let mut page = what.request()?;
            if page[0] == 0x1a {
                page[2] = 1;
            }
            Ok(sealed(page))
        }

        fn macro_key(&mut self, _: Duration) -> Result<Option<u8>> {
            Ok(None)
        }
    }

    fn play(ignores: std::ops::Range<usize>) -> (Result<()>, String) {
        let mut dev = Player { lights: DARK, counts: [7; KEYS], ignores, sent: vec![] };
        let mut out = vec![];
        let result = learn(&mut dev, |_| (), &mut out);
        assert_eq!(dev.sent.last(), Some(&Write::Base));
        (result, String::from_utf8(out).unwrap())
    }

    #[test]
    fn learns_every_key() {
        let (result, out) = play(0..0);
        result.unwrap();
        assert!(out.contains("light   0  key 127  Esc") && out.contains("light 102  key  64  Right"), "{out}");
        assert!(out.contains("Found 64 of 64"));
        // A key that is not pressed is passed over, but not for ever.
        let (result, out) = play(5..7);
        result.unwrap();
        assert!(out.contains("Found 62 of 64") && out.matches("no press").count() == 2);
        assert!(play(5..64).0.is_err() && play(0..1).0.is_err());
    }

    #[test]
    fn only_a_single_change_counts() {
        let old = [5; KEYS];
        let mut new = old;
        assert_eq!(changed(&old, &new), None);
        new[47] += 2;
        assert_eq!(changed(&old, &new), Some(47));
        new[3] += 1;
        assert_eq!(changed(&old, &new), None);
    }
}

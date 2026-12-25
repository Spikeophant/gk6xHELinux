//! The keys of the GK64, by light, with what they send as in crate::layout. Found
//! with semitek-map on the owner's board on 2026-12-25.
use super::light::{DARK, Picture};
use crate::layout::BASE;
use crate::rgb::for_leds;
use crate::theme::Theme;

/// First light of a run of neighbors, and the HID usage of each key.
const RUNS: &[(usize, &[u8])] = &[
    // Escape. 1 to Backspace.
    (0, &[0x29]),
    (2, &[0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2d, 0x2e, 0x2a]),
    // Tab. Q to backslash.
    (22, &[0x2b]),
    (24, &[0x14, 0x1a, 0x08, 0x15, 0x17, 0x1c, 0x18, 0x0c, 0x12, 0x13, 0x2f, 0x30, 0x31]),
    // Caps Lock. A to quote. Enter.
    (44, &[0x39]),
    (46, &[0x04, 0x16, 0x07, 0x09, 0x0a, 0x0b, 0x0d, 0x0e, 0x0f, 0x33, 0x34]),
    (58, &[0x28]),
    // Shift. Z to slash, right Shift, Up, Delete.
    (66, &[0xe1]),
    (68, &[0x1d, 0x1b, 0x06, 0x19, 0x05, 0x11, 0x10, 0x36, 0x37, 0x38, 0xe5, 0x52, 0x4c]),
    // Ctrl, Super, Alt. Space. Fn, right Ctrl, Left, Down, Right.
    (88, &[0xe0, 0xe3, 0xe2]),
    (94, &[0x2c]),
    (98, &[FN, 0xe4, 0x50, 0x51, 0x4f]),
];
/// Fn has no usage. 0 is not one either.
const FN: u8 = 0;

/// Light and binding of every key, in reading order.
pub fn keys() -> impl Iterator<Item = (usize, u32)> {
    RUNS.iter().flat_map(|&(first, usages)| {
        usages.iter().enumerate().map(move |(n, &usage)| {
            (first + n, if usage == FN { 0x0a010000 } else { u32::from(usage) << 8 })
        })
    })
}

/// A theme for the GK68 on the keys that are here too, which is all of them.
pub fn themed(theme: &Theme) -> Picture {
    let mut out = DARK;
    for (light, key) in keys() {
        let slot = BASE.iter().position(|&other| other == key);
        out[light] = slot.and_then(|slot| theme.color(slot)).map_or([0; 3], for_leds);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_its_own_light() {
        let mut all: Vec<_> = keys().collect();
        assert_eq!(all.len(), 64);
        assert!(all.is_sorted_by(|a, b| a.0 < b.0));
        assert!(all.iter().all(|(_, key)| BASE.contains(key)));
        all.sort_by_key(|k| k.1);
        all.dedup_by_key(|k| k.1);
        assert_eq!(all.len(), 64);
    }

    #[test]
    fn cyberpastel_on_every_key() {
        let file = serde_json::from_str(include_str!("../../themes/cyberpastel.json")).unwrap();
        let picture = themed(&Theme::parse(&file).unwrap());
        let color = |hex: [u8; 3]| for_leds(hex);
        assert_eq!(picture[0], color([0xf0, 0x91, 0xeb]), "Escape");
        assert_eq!(picture[46], color([0x78, 0x50, 0xdc]), "A");
        assert_eq!(picture[98], color([0xc8, 0xa5, 0xff]), "Fn");
        for light in [79, 80, 100, 101, 102] {
            assert_eq!(picture[light], color([0x64, 0xe1, 0xd2]), "{light}");
        }
        assert_eq!(picture.iter().filter(|c| **c != [0; 3]).count(), 64);
    }
}

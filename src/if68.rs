//! The Yunzii IF68, a QMK keyboard with a knob and a screen. Layout, names and
//! effects come from Yunzii's VIA file of 2026-03-07.
use crate::Usb;
use crate::via::{Board, DESC};

pub const IF68: Board = Board {
    usb: Usb {
        name: "Yunzii IF68",
        vendor: "36b0",
        id: "30ee",
        product: "YUNZII IF68 Keyboard",
        interface: "01",
        descriptor: DESC,
    },
    lock: "if68.lock",
    rows: 5,
    cols: 16,
    keys: &[
        &[
            (0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (0, 6), (0, 7), (0, 8), (0, 9),
            (0, 10), (0, 11), (0, 12), (0, 13), (4, 7),
        ],
        &[
            (1, 0), (1, 1), (1, 2), (1, 3), (1, 4), (1, 5), (1, 6), (1, 7), (1, 8), (1, 9),
            (1, 10), (1, 11), (1, 12), (1, 13),
        ],
        &[
            (2, 0), (2, 1), (2, 2), (2, 3), (2, 4), (2, 5), (2, 6), (2, 7), (2, 8), (2, 9),
            (2, 10), (2, 11), (2, 13),
        ],
        &[
            (3, 0), (3, 2), (3, 3), (3, 4), (3, 5), (3, 6), (3, 7), (3, 8), (3, 9), (3, 10),
            (3, 11), (3, 13), (3, 14),
        ],
        &[
            (4, 0), (4, 1), (4, 2), (4, 5), (4, 9), (4, 10), (4, 13), (4, 14), (4, 15),
        ],
    ],
    // The rest are one unit wide with nothing in front.
    shapes: &[
        ((0, 13), 2.0, 0.0), ((4, 7), 1.0, 0.2), ((1, 0), 1.5, 0.0), ((1, 13), 1.5, 0.0),
        ((2, 0), 1.75, 0.0), ((2, 13), 2.25, 0.0), ((3, 0), 2.25, 0.0), ((3, 13), 1.75, 0.0),
        ((4, 0), 1.25, 0.0), ((4, 1), 1.25, 0.0), ((4, 2), 1.25, 0.0), ((4, 5), 6.25, 0.0),
        ((4, 9), 1.25, 0.0), ((4, 10), 1.25, 0.0), ((4, 13), 1.0, 0.5),
    ],
    knob: Some((4, 7)),
    old: false,
    // Fn+A goes to layer 0 and Fn+S to layer 1. Their Fn keys hold 2 and 3.
    layers: &["Windows", "Mac", "Fn (Windows)", "Fn (Mac)"],
    typing_layers: 2,
    locked: &[(2, 13), (4, 10)],
    // U, which sends a plain U there.
    spare: (1, 7),
    reset: 0x7e0a,
    reset_at: None,
    proof: &[],
    // Screen restart is said to be harmless, but on the related RT82 the names
    // are off by one there, and it starts the bootloader.
    never: &[0x7e14, 0x7e15, 0x7e16],
    // Up to Screen restart as in Yunzii's file. Capitals are not to be assigned.
    // The other seven are not in the file. Their names are what the manual says
    // about the keys that held them in the first read, on 2026-12-24.
    custom: &[
        "2.4 GHz", "Bluetooth 1", "Bluetooth 2", "Bluetooth 3", "USB mode", "Battery check",
        "Win lock", "6-key/NKRO", "Siri", "Light on/off", "RESET KEYBOARD", "Debounce step",
        "Sleep", "Deep sleep", "Screen home", "Screen typing", "Screen GIF", "Screen next mode",
        "Screen next GIF", "Screen on/off", "SCREEN BOOT", "SCREEN RESET", "Screen restart",
        "12/24 hour", "Screen picture", "White light", "Knob left", "Knob right", "Knob press",
        "Knob mode",
    ],
    effects: &[
        "none", "solid color", "alphas mods", "gradient up down", "gradient left right",
        "breathing", "band sat", "band val", "band pinwheel sat", "band pinwheel val",
        "band spiral sat", "band spiral val", "cycle all", "cycle left right", "cycle up down",
        "cycle out in", "cycle out in dual", "rainbow moving chevron", "cycle pinwheel",
        "cycle spiral", "dual beacon", "rainbow beacon", "rainbow pinwheels", "flower blooming",
        "raindrops", "jellybean raindrops", "hue breathing", "hue pendulum", "hue wave",
        "pixel flow", "digital rain", "solid reactive", "solid reactive wide",
        "solid reactive multiwide", "solid reactive cross", "solid reactive multicross",
        "solid reactive nexus", "solid reactive multinexus", "splash", "multisplash",
        "solid splash", "solid multisplash", "starlight", "starlight dual hue",
        "starlight dual sat", "riverflow",
    ],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_its_own_place() {
        let mut keys: Vec<_> = IF68.keys.concat();
        assert_eq!(keys.len(), 64);
        assert!(keys.iter().all(|&(row, col)| row < IF68.rows && col < IF68.cols));
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), 64);
        assert!(IF68.knob.is_some_and(|knob| keys.contains(&knob)));
        assert!(IF68.shapes.iter().all(|(at, ..)| keys.contains(at)));
        for (code, name) in [(IF68.reset, "RESET KEYBOARD"), (0x7e14, "SCREEN BOOT"), (0x7e15, "SCREEN RESET")] {
            assert_eq!(crate::via::keycode(code, IF68.custom), name);
        }
        assert_eq!((IF68.custom.len(), IF68.effects.len()), (30, 46));
    }

    #[test]
    fn rows_are_as_wide_as_in_the_file() {
        let widths = IF68.keys.iter().map(|row| {
            row.iter().map(|&at| IF68.shape(at)).map(|(width, gap)| width + gap).sum::<f32>()
        });
        for (got, want) in widths.zip([16.2, 15.0, 15.0, 15.0, 16.0]) {
            assert!((got - want).abs() < 0.01, "{got} {want}");
        }
    }
}

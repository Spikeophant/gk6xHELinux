//! The Keyhive UT47.2, a 40% keyboard with QMK. Layout and layers come from
//! keyboards/keyhive/ut472 in qmk_firmware (tag 0.22.0, and master on 2026-12-25).
//! Changes go through live_via. With the right layer key, left Ctrl starts its bootloader.
use crate::Usb;
use crate::via::{Board, DESC};

pub const UT472: Board = Board {
    usb: Usb {
        name: "Keyhive UT47.2",
        vendor: "a103",
        id: "0472",
        product: "UT47.2",
        interface: "01",
        descriptor: DESC,
    },
    lock: "ut472.lock",
    rows: 4,
    cols: 12,
    keys: &[
        &[
            (0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (0, 6), (0, 7), (0, 8), (0, 9),
            (0, 10), (0, 11),
        ],
        &[
            (1, 0), (1, 1), (1, 2), (1, 3), (1, 4), (1, 5), (1, 6), (1, 7), (1, 8), (1, 9),
            (1, 10), (1, 11),
        ],
        &[
            (2, 0), (2, 1), (2, 2), (2, 3), (2, 4), (2, 5), (2, 6), (2, 7), (2, 8), (2, 9),
            (2, 10), (2, 11),
        ],
        // Nothing is at 3, 6. Space covers it.
        &[
            (3, 0), (3, 1), (3, 2), (3, 3), (3, 4), (3, 5), (3, 7), (3, 8), (3, 9), (3, 10),
            (3, 11),
        ],
    ],
    shapes: &[
        ((0, 11), 1.5, 0.0), ((1, 0), 1.25, 0.0), ((1, 11), 1.25, 0.0), ((2, 0), 1.5, 0.0),
        ((3, 4), 1.25, 0.0), ((3, 5), 2.0, 0.0), ((3, 7), 1.25, 0.0),
    ],
    knob: None,
    old: true,
    layers: &["Base", "Right", "Left", "Tab"],
    typing_layers: 1,
    // Shift/Enter, and the keys for layers 2 and 1.
    locked: &[(2, 11), (3, 4), (3, 7)],
    spare: (2, 5),
    // The bootloader, which is stock with the right layer key and left Ctrl.
    reset: 0x5c00,
    reset_at: Some((1, 3, 0)),
    // Shift/Enter has other numbers in QMK up to 0.12.
    proof: &[((2, 11), 0x5cd9), ((3, 4), 0x5102), ((3, 7), 0x5101)],
    // Debug, and the neighbors of the EEPROM reset, which is 5cde by QMK's list.
    never: &[0x5c01, 0x5cda, 0x5cdb, 0x5cdc, 0x5cdd, 0x5cde, 0x5cdf],
    custom: &[],
    // By rgblight's mode, as in rgblight.h of QMK 0.13. It has more after these.
    effects: &[
        "off", "solid color", "breathing 1", "breathing 2", "breathing 3", "breathing 4",
        "rainbow mood 1", "rainbow mood 2", "rainbow mood 3", "rainbow swirl 1",
        "rainbow swirl 2", "rainbow swirl 3", "rainbow swirl 4", "rainbow swirl 5",
        "rainbow swirl 6", "snake 1", "snake 2", "snake 3", "snake 4", "snake 5", "snake 6",
        "knight 1", "knight 2", "knight 3", "christmas", "gradient 1", "gradient 2",
        "gradient 3", "gradient 4", "gradient 5", "gradient 6", "gradient 7", "gradient 8",
        "gradient 9", "gradient 10",
    ],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_is_the_one_in_qmk() {
        let mut keys: Vec<_> = UT472.keys.concat();
        assert_eq!(keys.len(), 47);
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), 47);
        assert!(keys.iter().all(|&(row, col)| row < UT472.rows && col < UT472.cols));
        assert!(UT472.shapes.iter().all(|(at, ..)| keys.contains(at)));
        assert!(UT472.locked.iter().all(|at| keys.contains(at)));
        for row in UT472.keys {
            assert_eq!(row.iter().map(|&at| UT472.shape(at).0).sum::<f32>(), 12.5);
        }
    }
}

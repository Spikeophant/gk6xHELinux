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
    rows: 5,
    cols: 16,
    // The last one in the first row is the knob press.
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
    custom: &[
        "2.4G", "BLE1", "BLE2", "BLE3", "USB", "BAT", "WLO", "SIX_N", "IOS_SIRI", "RTOG",
        "U_EE_CLR", "KEY_DEB", "KbPrSlp", "KbdSecS", "HOME_MODE", "KEY_MODE", "GIF_MODE",
        "LOOP_MODE", "GIF_CHAGE", "SHUTDOWN", "LVGL_BOOT", "RESET_BOOT", "LVGL_OPEN",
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
        assert_eq!((IF68.custom.len(), IF68.effects.len()), (23, 46));
    }
}

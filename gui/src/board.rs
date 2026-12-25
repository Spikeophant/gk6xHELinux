//! Where the keys sit. Widths follow the vendor's own drawing of the GK68.
use gk68::decode::position;

/// Vendor units: a normal key is 40 wide with a gap of 6.
pub const GAP: f32 = 6.0;
pub const KEY: f32 = 40.0;
/// Around the keys, inside the frame.
pub const PADDING: f32 = 16.0;
/// Kept clear on the right for the scrollbar.
pub const SCROLLBAR: f32 = 16.0;

/// Pixels for one vendor unit, so that the longest row is as wide as the window.
/// The room is all there is below the header. Some of it is left for the rest.
pub fn scale(room: iced::Size, longest: f32, rows: usize) -> f32 {
    let wide = (room.width - SCROLLBAR - 2.0 * PADDING) / longest;
    let high = room.height * 0.65 / (rows as f32 * (KEY + GAP));
    // Smaller than this cannot be read.
    wide.min(high).max(0.9)
}

/// Text on a key.
pub fn letters(scale: f32) -> f32 {
    12.0 / 1.3 * scale
}

/// The longest row of the GK68.
pub fn longest() -> f32 {
    let width = |row: &&[(&str, f32)]| row.iter().map(|key| key.1 + GAP).sum::<f32>() - GAP;
    ROWS.iter().map(width).fold(0.0, f32::max)
}

/// Name as in the key maps, and width. The last column is the knob strip.
const ROWS: [&[(&str, f32)]; 5] = [
    &[
        ("Esc", KEY), ("1", KEY), ("2", KEY), ("3", KEY), ("4", KEY), ("5", KEY), ("6", KEY),
        ("7", KEY), ("8", KEY), ("9", KEY), ("0", KEY), ("-", KEY), ("=", KEY),
        ("Backspace", 90.0), ("Knob press", KEY), ("Knob up", KEY),
    ],
    &[
        ("Tab", 66.0), ("Q", KEY), ("W", KEY), ("E", KEY), ("R", KEY), ("T", KEY), ("Y", KEY),
        ("U", KEY), ("I", KEY), ("O", KEY), ("P", KEY), ("[", KEY), ("]", KEY),
        ("Backslash", 64.0), ("Delete", KEY), ("Knob down", KEY),
    ],
    &[
        ("Caps Lock", 72.0), ("A", KEY), ("S", KEY), ("D", KEY), ("F", KEY), ("G", KEY),
        ("H", KEY), ("J", KEY), ("K", KEY), ("L", KEY), (";", KEY), ("Quote", KEY),
        ("Enter", 104.0), ("Page Up", KEY),
    ],
    &[
        ("L Shift", 92.0), ("Z", KEY), ("X", KEY), ("C", KEY), ("V", KEY), ("B", KEY),
        ("N", KEY), ("M", KEY), (",", KEY), (".", KEY), ("/", KEY), ("R Shift", 84.0),
        ("Up", KEY), ("Page Down", KEY),
    ],
    &[
        ("L Ctrl", 48.0), ("L Super", 48.0), ("L Alt", 48.0), ("Space", 296.0),
        ("R Alt", KEY), ("Fn", KEY), ("R Ctrl", KEY), ("Left", KEY), ("Down", KEY),
        ("Right", KEY),
    ],
];

pub struct Cap {
    pub slot: usize,
    pub width: f32,
}

/// Matrix slots in physical order.
pub fn rows() -> Vec<Vec<Cap>> {
    let slot = |name: &str| (0..128).find(|&i| position(i) == name).expect("known key");
    let cap = |&(name, width): &(&str, f32)| Cap { slot: slot(name), width };
    ROWS.iter().map(|row| row.iter().map(cap).collect()).collect()
}

/// Short text for a key cap.
pub fn short(label: &str) -> String {
    match label {
        "empty" => "none".into(),
        "Backslash" => "\\".into(),
        "Quote" => "'".into(),
        "Grave" => "`".into(),
        "Caps Lock" => "Caps".into(),
        "Delete" => "Del".into(),
        "Insert" => "Ins".into(),
        "Page Up" => "PgUp".into(),
        "Page Down" => "PgDn".into(),
        "Print Screen" => "PrtSc".into(),
        "Scroll Lock" => "ScrLk".into(),
        "Volume up" => "Vol+".into(),
        "Volume down" => "Vol-".into(),
        "Play/pause" => "Play".into(),
        "Next track" => "Next".into(),
        "Previous track" => "Prev".into(),
        "Battery check" => "Batt".into(),
        "Power save" => "Save".into(),
        "Windows mode" => "Win".into(),
        "Mac mode" => "Mac".into(),
        "Win lock" => "WLock".into(),
        "Cycle effects" => "FX".into(),
        "Effect group 1" => "FX 1".into(),
        "Effect group 2" => "FX 2".into(),
        "Next effect" => "FX+".into(),
        "Previous effect" => "FX-".into(),
        "Brightness +" => "Bri+".into(),
        "Brightness -" => "Bri-".into(),
        "Speed +" => "Spd+".into(),
        "Speed -" => "Spd-".into(),
        "Light on/off" => "Light".into(),
        "Light brighter" => "Bri+".into(),
        "Light dimmer" => "Bri-".into(),
        "Effect faster" => "Spd+".into(),
        "Effect slower" => "Spd-".into(),
        "Hue up" => "Hue+".into(),
        "Hue down" => "Hue-".into(),
        "Debounce step" => "Bounce".into(),
        "6-key/NKRO" => "NKRO".into(),
        "Cycle color" => "Color".into(),
        "2.4 GHz" => "2.4G".into(),
        "BOOTLOADER" => "Boot".into(),
        "Calculator" => "Calc".into(),
        "Computer" => "PC".into(),
        _ if let Some(key) = label.strip_prefix("Shift+") => {
            // As on a US layout, like all names here.
            const PLAIN: &str = "1234567890-=[];,./";
            const SHIFTED: &str = "!@#$%^&*()_+{}:<>?";
            match key {
                "Grave" => "~".into(),
                "Backslash" => "|".into(),
                "Quote" => "\"".into(),
                _ => {
                    let at = PLAIN.chars().position(|c| key == c.to_string());
                    at.and_then(|n| SHIFTED.chars().nth(n)).map_or_else(|| label.into(), String::from)
                }
            }
        }
        _ if label.starts_with("Bluetooth ") => label.replace("Bluetooth ", "BT"),
        _ if label.starts_with("Hold layer ") => "Fn".into(),
        _ if label.starts_with("Go to layer ") => label.replace("Go to layer", "Layer"),
        _ if label.starts_with("Unknown") => "?".into(),
        _ => label.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gk68::keymap::is_target;

    #[test]
    fn shifted_keys_show_their_symbol() {
        for (label, want) in [("Shift+1", "!"), ("Shift+/", "?"), ("Shift+0", ")"), ("Shift+Grave", "~"), ("Shift+A", "Shift+A")] {
            assert_eq!(short(label), want);
        }
    }

    #[test]
    fn every_real_key_appears_once() {
        let mut slots: Vec<_> = rows().iter().flatten().map(|cap| cap.slot).collect();
        assert_eq!(slots.len(), 70);
        slots.sort();
        slots.dedup();
        assert_eq!(slots.len(), 70);
        // All keys that can change are here. Insert, slot 85, is not a key.
        assert!((0..128).filter(|&i| is_target(i)).all(|i| slots.contains(&i)));
        assert!(!slots.contains(&85));
    }

    #[test]
    fn rows_line_up() {
        // Everything up to the right-hand column is equally wide in each row.
        for (row, keys) in rows().iter().zip([15, 15, 14, 14, 10]) {
            let keys = &row[..keys];
            let width: f32 = keys.iter().map(|k| k.width + GAP).sum();
            assert!((width - 740.0).abs() <= 2.0, "{width}");
        }
    }

    #[test]
    fn keyboards_fill_the_window() {
        let scale = |width, height| scale(iced::Size::new(width, height), 700.0, 5);
        let fill = |width: f32, scale: f32| width - SCROLLBAR - 2.0 * PADDING - 700.0 * scale;
        assert!(fill(1080.0, scale(1080.0, 760.0)).abs() < 0.01);
        assert!(fill(2500.0, scale(2500.0, 1300.0)).abs() < 0.01);
        // Flat windows still have room for what is below.
        assert!(scale(3000.0, 500.0) * 5.0 * (KEY + GAP) < 326.0);
        assert_eq!(scale(300.0, 300.0), 0.9);
    }
}

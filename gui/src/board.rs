//! Where the keys sit. Widths follow the vendor's own drawing of the GK68.
use gk68::decode::position;

/// Vendor units: a normal key is 40 wide with a gap of 6.
pub const GAP: f32 = 6.0;
pub const KEY: f32 = 40.0;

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
}

//! Offline interpretation only. Every byte offset is checked by Snapshot::parse.
use crate::hex;
use crate::layout::{BASE, MAC, WIN};
use crate::snapshot::{Snapshot, matrix_name};
use std::collections::BTreeMap;
use std::fmt::Write;

pub(crate) fn usage(n: u8) -> String {
    match n {
        4..=29 => char::from(b'A' + (n - 4)).to_string(),
        30..=38 => (n - 29).to_string(),
        39 => "0".into(),
        40..=57 => [
            "Enter",
            "Esc",
            "Backspace",
            "Tab",
            "Space",
            "-",
            "=",
            "[",
            "]",
            "Backslash",
            "Non-US #",
            ";",
            "Quote",
            "Grave",
            ",",
            ".",
            "/",
            "Caps Lock",
        ][usize::from(n - 40)]
        .into(),
        58..=69 => format!("F{}", n - 57),
        70..=82 => [
            "Print Screen",
            "Scroll Lock",
            "Pause",
            "Insert",
            "Home",
            "Page Up",
            "Delete",
            "End",
            "Page Down",
            "Right",
            "Left",
            "Down",
            "Up",
        ][usize::from(n - 70)]
        .into(),
        101 => "Menu".into(),
        104..=115 => format!("F{}", n - 91),
        224..=231 => [
            "L Ctrl", "L Shift", "L Alt", "L Super", "R Ctrl", "R Shift", "R Alt", "R Super",
        ][usize::from(n - 224)]
        .into(),
        _ => format!("HID 0x{n:02x}"),
    }
}

pub fn binding(value: u32) -> String {
    let label = match value.to_be_bytes() {
        [0, 0, 0, 0] => "empty",
        [0, a, b, c] => {
            return [a, b, c]
                .into_iter()
                .filter(|&n| n != 0)
                .map(usage)
                .collect::<Vec<_>>()
                .join("+");
        }
        [3, 0, 0xb5, 0] => "Next track",
        [3, 0, 0xb6, 0] => "Previous track",
        [3, 0, 0xcd, 0] => "Play/pause",
        [3, 0, 0xe2, 0] => "Mute",
        [3, 0, 0xe9, 0] => "Volume up",
        [3, 0, 0xea, 0] => "Volume down",
        [9, mode, id, _] => {
            return format!(
                "Macro #{id} ({}, 0x{value:08x})",
                match mode {
                    0 => "repeat",
                    1 => "toggle",
                    2 => "while held",
                    _ => "unknown mode",
                }
            );
        }
        [10, 1, 0, 0] => "Fn",
        [10, 3, 0, 0] => "Win lock",
        [10, 5, 0, 0] => "Windows mode",
        [10, 5, 1, 0] => "Mac mode",
        [10, 8, 0, 0] => "Battery check",
        [10, 12, 0, 0] => "Power save",
        [13, 1, 0, 0] => "Cycle effects",
        [13, 1, 1, 0] => "Next effect",
        [13, 1, 2, 0] => "Previous effect",
        // Not in the vendor table. Named after what they do on the board.
        [13, 1, 4, 0] => "Effect group 1",
        [13, 1, 5, 0] => "Effect group 2",
        [13, 2, 1, 0] => "Brightness +",
        [13, 2, 2, 0] => "Brightness -",
        [13, 3, 1, 0] => "Speed +",
        [13, 3, 2, 0] => "Speed -",
        [13, 5, 1, 0] => "Cycle color",
        [14, 0, n @ 0..=2, 0] => return format!("Bluetooth {}", n + 1),
        [14, 0, 5, 0] => "2.4 GHz",
        [24, a, b, t] => {
            return format!(
                "Mod-tap {} / {} ({} ms)",
                usage(a),
                usage(b),
                u16::from(t) * 10
            );
        }
        _ => return format!("Unknown 0x{value:08x}"),
    };
    label.into()
}

pub fn position(i: usize) -> String {
    match i {
        90 => "Knob down".into(),
        91 => "Knob up".into(),
        92 => "Knob press".into(),
        93..=95 => "Auxiliary".into(),
        _ if BASE[i] == 0 => "Unmapped".into(),
        _ => binding(BASE[i]),
    }
}

pub fn slot(data: &[u8], i: usize) -> u32 {
    u32::from_be_bytes(data[i * 4..i * 4 + 4].try_into().unwrap())
}

fn keymap(out: &mut String, s: &Snapshot, all: bool) {
    writeln!(
        out,
        "\nKeymap   (zero-based slots, compared with vendor defaults)"
    )
    .unwrap();
    let mut zero = 0;
    let mut macros = 0;
    let mut referenced = std::collections::BTreeSet::new();
    for index in 0..18 {
        let name = matrix_name(index);
        let data = &s.reports[&name];
        let auxiliary = index < 16 && index % 4 != 0;
        let default = match index {
            16 => &WIN,
            17 => &MAC,
            _ => &BASE,
        };
        if auxiliary && data.iter().all(|&b| b == 0) {
            zero += 1;
            continue;
        }
        let mut lines = vec![];
        let mut count = 0;
        for (i, &original) in default.iter().enumerate() {
            let actual = slot(data, i);
            let changed = if auxiliary {
                actual != 0
            } else {
                actual != original
            };
            if changed {
                count += 1;
            }
            if actual >> 24 == 9 {
                macros += 1;
                referenced.insert(actual.to_be_bytes()[2]);
            }
            if changed || (all && !auxiliary && (BASE[i] != 0 || actual != 0)) {
                let desc = if changed && !auxiliary {
                    format!("{} -> {}", binding(original), binding(actual))
                } else {
                    binding(actual)
                };
                lines.push(format!(
                    "  {i:>3}  {:<13} {actual:08x}  {desc}",
                    position(i)
                ));
            }
        }
        let summary = if auxiliary {
            "nonzero slots"
        } else {
            "differences"
        };
        write!(out, "{name:<14} {count} {summary}").unwrap();
        if !auxiliary && index < 16 {
            write!(
                out,
                "   knob  {} / {} / {}",
                binding(slot(data, 90)),
                binding(slot(data, 91)),
                binding(slot(data, 92))
            )
            .unwrap();
        }
        out.push('\n');
        for line in lines {
            writeln!(out, "{line}").unwrap();
        }
    }
    writeln!(out,"{zero}/12 auxiliary banks returned zeros (empty or unsupported).\n{macros} macro references.").unwrap();
    if s.extended {
        let mut zero_slots = 0;
        let mut ff_slots = 0;
        for id in 0..50 {
            let bytes = &s.reports[&format!("macro{id}")];
            let uniform = bytes.iter().all(|&b| b == bytes[0]);
            let filled = uniform && matches!(bytes[0], 0 | 255);
            let status = if filled && bytes[0] == 0 {
                zero_slots += 1;
                "zero-filled".to_owned()
            } else if filled {
                ff_slots += 1;
                "FF-filled".to_owned()
            } else {
                let body = macro_summary(bytes);
                format!("repeat field {}, {body}", word(bytes, 0))
            };
            let used = referenced.contains(&id);
            if used || !filled {
                // Past the last real slot, reads show stored pictures.
                let status = if id < crate::live_macro::SLOTS.into() { status } else { "not a macro, picture storage".into() };
                writeln!(
                    out,
                    "  Macro #{id}  {}  {status}",
                    if used { "referenced" } else { "unreferenced" }
                )
                .unwrap();
            }
        }
        writeln!(
            out,
            "50 macro slots queried, {ff_slots} FF-filled and {zero_slots} zero-filled."
        )
        .unwrap();
        for id in referenced.range(50..) {
            writeln!(out, "  WARNING: macro #{id} is outside the captured range.").unwrap();
        }
    } else {
        out.push_str("Macro bodies absent.\n");
    }
}

// Summarize the v4 variable-width event records without disclosing keystrokes.
fn macro_summary(bytes: &[u8]) -> String {
    let mut rest = &bytes[2..];
    let mut count = 0;
    while !rest.is_empty() {
        if rest.starts_with(&[0; 4]) || rest.iter().all(|&b| b == 0) {
            if rest.iter().any(|&b| b != 0) {
                return format!("{count} events, nonzero data after terminator (unverified)");
            }
            return format!("{count} events");
        }
        if rest.len() < 2 {
            return "truncated event".into();
        }
        let size = match rest[0] {
            4..=244 if rest[1] & 127 != 0 => 2,
            4..=244 => 4,
            249 if rest[1] == 0 => 6,
            249 => 4,
            _ => return format!("unrecognized data after {count} events"),
        };
        if size > rest.len() {
            return "truncated event".into();
        }
        rest = &rest[size..];
        count += 1;
    }
    format!("{count} events, no terminator")
}

pub fn word(data: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([data[i], data[i + 1]])
}

pub fn lights(v: &[u8], side: bool) -> String {
    let effects = [
        "Off",
        "Steady",
        "Breathing",
        "Neon",
        "Wave",
        "Ripple",
        "Raindrop",
        "Snake",
        "Key press",
        "Converge",
        "Sine wave",
        "Kaleidoscope",
        "Line wave",
        "Custom picture",
        "Laser",
        "Circle wave",
        "Dazzling",
        "Rain down",
        "Meteor",
        "Key release",
        "Music 3",
        "Screen color",
        "Music 2",
        "Train",
        "Fireworks",
        "User color",
    ];
    let mode = match (side, v[1]) {
        (true, 5) => "Snake",
        (true, 6) => "Music 2",
        (true, 14) => "Raindrop",
        (true, 15) => "Flowers",
        (true, _) if v[1] > 5 => "Unknown",
        _ => effects.get(usize::from(v[1])).copied().unwrap_or("Unknown"),
    };
    let speed = if side {
        Some(v[2])
    } else {
        4u8.checked_sub(v[2])
    };
    let color = match (if side && v[1] == 6 { 22 } else { v[1] }, v[4] & 15) {
        (20 | 22, 0) => "dazzle",
        (20 | 22, _) => "music",
        (_, 8) => "dazzle",
        (_, 7) => "custom",
        (_, 0..=6) => "preset",
        _ => "unknown",
    };
    format!(
        "{mode} ({}), brightness {}, speed {}, option {}, {color} ({}), stored #{}",
        v[1],
        v[3],
        speed.map_or_else(|| format!("unknown (raw {})", v[2]), |n| n.to_string()),
        v[4] >> 4,
        v[4] & 15,
        hex(&v[5..8])
    )
}

fn flag(b: u8) -> String {
    match b {
        0 => "off".into(),
        1 => "on".into(),
        _ => format!("unknown ({b})"),
    }
}

fn settings(out: &mut String, s: &Snapshot, all: bool) {
    let r = &s.reports;
    let o = &r["options"];
    let t = &r["sleep"];
    let rate = r["rate"][2];
    let hz = if rate <= 6 {
        format!("{} Hz", 8000 >> rate)
    } else {
        format!("unknown ({rate})")
    };
    let os = match o[1] {
        0 => "Windows",
        1 => "Mac",
        2 => "iOS",
        3 => "Android",
        _ => "Unknown",
    };
    writeln!(
        out,
        "Polling    {hz}   debounce {} (raw)   power save {}",
        r["debounce"][1],
        flag(r["power"][1])
    )
    .unwrap();
    writeln!(
        out,
        "Fn         {os} ({}) profile {}   WASD swap {}   Auto OS {}",
        o[1],
        o[2],
        flag(o[5]),
        flag(r["auto_os"][1])
    )
    .unwrap();
    writeln!(
        out,
        "Options    Mistouch prevention {}   RT stability code {}",
        flag(o[3]),
        o[4]
    )
    .unwrap();
    writeln!(
        out,
        "Sleep      Bluetooth {} s / deep {} s   2.4 GHz {} s / deep {} s",
        word(t, 8),
        word(t, 12),
        word(t, 10),
        word(t, 14)
    )
    .unwrap();
    writeln!(out, "Side RGB   {}", lights(&r["side_rgb"], true)).unwrap();
    for i in 0..5 {
        let data = &r[&format!("picture{i}")];
        let mut colors: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (j, rgb) in data.as_chunks::<3>().0.iter().enumerate() {
            if *rgb != [0, 0, 0] {
                colors
                    .entry(hex(rgb))
                    .or_default()
                    .push(format!("{}[{j}]", position(j)));
            }
        }
        writeln!(
            out,
            "Picture {i}  nonblack slots {}   distinct colors {}",
            colors.values().map(Vec::len).sum::<usize>(),
            colors.len()
        )
        .unwrap();
        if all {
            for (color, keys) in colors {
                writeln!(out, "  #{color}  {}", keys.join(", ")).unwrap();
            }
        }
    }
}

/// Travel units per millimeter.
pub fn precision(s: &Snapshot) -> f64 {
    let features = &s.reports["features"];
    match (features[1], features[2]) {
        (0xaa, 1) => 200.,
        (0xaa, 2) => 1000.,
        _ => 100.,
    }
}

fn magnetic(out: &mut String, s: &Snapshot, all: bool) {
    let r = &s.reports;
    let precision = precision(s);
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (i, &key) in BASE.iter().enumerate().take(90) {
        if key == 0 {
            continue;
        }
        let m = r["modes"][i];
        let mode = match m & 127 {
            0 => "Normal",
            2 => "DKS",
            3 => "Mod-tap",
            4 => "Toggle hold",
            5 => "Toggle dots",
            7 => "Snap",
            _ => "Unknown",
        };
        let switch = match r["switches"][i] {
            0 => "高特",
            1 => "磁玉",
            2 => "磁玉pro",
            3 => "磁玉gaming",
            5 => "万磁王",
            7 => "Mechanical",
            8 => "磁白轴",
            17 => "幻晶白",
            32 => "幻晶蓝",
            _ => "Unknown",
        };
        let mm = |name: &str| f64::from(word(&r[name], 2 * i)) / precision;
        let mut desc = format!("{mode} (0x{m:02x}), switch {switch} ({})", r["switches"][i]);
        if matches!(m & 127, 0 | 7) {
            write!(
                desc,
                ", actuation {:.3} mm, release {:.3} mm, dead zones top {:.3} / bottom {:.3} mm",
                mm("actuation"),
                mm("release"),
                f64::from(r["top_deadzone"][i]) / precision,
                mm("bottom_deadzone")
            )
            .unwrap();
        }
        if m & 128 != 0 {
            write!(
                desc,
                ", RT press {:.3} / release {:.3} mm",
                mm("rt_press"),
                mm("rt_release")
            )
            .unwrap();
        } else {
            desc.push_str(", RT off");
        }
        match m & 127 {
            2 => write!(
                desc,
                ", DKS top {:.3} mm, flags {}",
                mm("dks_top"),
                hex(&[0, 1, 2, 3].map(|plane| r["dks_flags"][plane * 128 + i]))
            )
            .unwrap(),
            3 => write!(desc, ", hold {} ms", u16::from(r["mt_time"][i]) * 10).unwrap(),
            7 => {
                if let Some(p) = r.get("snap_partner") {
                    write!(desc, ", partner slot {}", p[i]).unwrap();
                } else {
                    desc.push_str(", partner unavailable");
                }
            }
            _ => (),
        }
        groups
            .entry(desc)
            .or_default()
            .push(format!("{}[{i}]", position(i)));
    }
    writeln!(out, "\nMagnetic settings   (active profile only)").unwrap();
    for (desc, keys) in groups {
        writeln!(out, "{} keys   {desc}", keys.len()).unwrap();
        if all || keys.len() < 10 {
            writeln!(out, "  {}", keys.join(", ")).unwrap();
        }
    }
}

pub fn render(s: &Snapshot, all: bool) -> String {
    let pages = s.reports.values().map(|d| d.len() / 64).sum::<usize>();
    let mut out = format!(
        "Skyloong GK68   model 2967   USB 0x0405   profile {}\nPartial backup   {pages} reports + identity   not a recovery image\n",
        s.reports["profile"][1]
    );
    if !s.ambiguous.is_empty() {
        writeln!(
            out,
            "Provisional (zero fields match request bytes): {}",
            s.ambiguous.join(", ")
        )
        .unwrap();
    }
    writeln!(out, "Main RGB   {}", lights(&s.reports["rgb"], false)).unwrap();
    if s.extended {
        settings(&mut out, s, all);
    } else {
        out.push_str(
            "Legacy capture. No device options, pictures, side RGB or magnetic settings.\n",
        );
    }
    keymap(&mut out, s, all);
    if s.extended {
        magnetic(&mut out, s, all);
    }
    out.push_str(
        "\nNot covered: calibration, dynamic RGB frames, or inactive-profile magnetic settings.\n",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_and_unknown_assignments() {
        assert_eq!(position(11), "L Super");
        assert_eq!(position(17), "L Alt");
        assert_eq!(binding(MAC[11]), "Win lock");
        assert_eq!(binding(MAC[17]), "empty");
        assert_eq!(binding(WIN[17]), "Battery check");
        assert_eq!(binding(BASE[90]), "Volume down");
        assert_eq!(binding(BASE[91]), "Volume up");
        assert_eq!(binding(BASE[92]), "Mute");
        assert_eq!(binding(0x00e3e121), "L Super+L Shift+4");
        assert_eq!(binding(0x0d010400), "Effect group 1");
        assert_eq!(binding(0x0d010600), "Unknown 0x0d010600");
        assert!(binding(0x09012a00).contains("Macro #42"));
        assert_eq!(binding(0), "empty");
    }

    #[test]
    fn separate_led_speed_and_mode_tables() {
        let p = [0x87, 6, 1, 4, 8, 150, 150, 150];
        let main = lights(&p, false);
        let side = lights(&p, true);
        assert!(main.contains("Raindrop") && main.contains("speed 3") && main.contains("#969696"));
        assert!(side.contains("Music 2") && side.contains("speed 1"));
        assert!(lights(&[255; 8], false).contains("Unknown"));
    }

    #[test]
    fn macro_boundaries() {
        // Short keyboard, long mouse button, and extended mouse movement.
        assert_eq!(
            macro_summary(&[
                2, 0, 4, 129, 240, 0, 33, 0, 249, 0, 15, 18, 33, 0, 0, 0, 0, 0
            ]),
            "3 events"
        );
        assert!(macro_summary(&[0, 0, 249, 0, 15, 18]).contains("truncated"));
        assert!(macro_summary(&[0, 0, 0, 0, 0, 0, 1]).contains("unverified"));
        assert!(macro_summary(&[0, 0, 250, 1]).contains("unrecognized"));
    }
}

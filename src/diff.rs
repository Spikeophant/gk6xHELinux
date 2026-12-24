//! Offline comparison of two validated snapshots. Never opens the device.
//! Macro contents are withheld: only the fact that a slot differs is reported.
use crate::decode::{binding, lights, position, precision, slot, word};
use crate::hex;
use crate::snapshot::Snapshot;
use std::fmt::Write;

/// Documented fields of single-page reports. See PROTOCOL.md.
fn field(name: &str, byte: usize) -> &'static str {
    match (name, byte) {
        ("profile", 1) => "profile index",
        ("rgb" | "side_rgb", 1) => "mode",
        ("rgb" | "side_rgb", 2) => "speed",
        ("rgb" | "side_rgb", 3) => "brightness",
        ("rgb" | "side_rgb", 4) => "flags",
        ("rgb" | "side_rgb", 5) => "red",
        ("rgb" | "side_rgb", 6) => "green",
        ("rgb" | "side_rgb", 7) => "blue",
        ("rate", 2) => "polling rate code",
        ("power", 1) => "power saving",
        ("debounce", 1) => "debounce",
        ("options", 1) => "OS",
        ("options", 2) => "Fn index",
        ("options", 3) => "mistouch prevention",
        ("options", 4) => "RT stability code",
        ("options", 5) => "WASD swap",
        ("auto_os", 1) => "auto OS",
        ("sleep", 8 | 9) => "Bluetooth sleep, LE16",
        ("sleep", 10 | 11) => "2.4 GHz sleep, LE16",
        ("sleep", 12 | 13) => "Bluetooth deep sleep, LE16",
        ("sleep", 14 | 15) => "2.4 GHz deep sleep, LE16",
        ("features", 1) => "feature list marker",
        ("features", 2) => "precision code",
        ("rf", 1 | 2) => "RF version, LE16",
        _ => "undocumented",
    }
}

fn bytes(a: &[u8], b: &[u8], name: &str) -> Vec<String> {
    a.iter()
        .zip(b)
        .enumerate()
        .filter(|(_, (x, y))| x != y)
        .map(|(i, (x, y))| format!("byte {i:>2}  {x:02x} -> {y:02x}  {}", field(name, i)))
        .collect()
}

/// One line per changed position, given a formatter for each side.
fn slots(changed: impl Fn(usize) -> bool, show: impl Fn(usize) -> String) -> Vec<String> {
    (0..128)
        .filter(|&i| changed(i))
        .map(|i| format!("{i:>3}  {:<13} {}", position(i), show(i)))
        .collect()
}

fn group(name: &str, old: &Snapshot, new: &Snapshot) -> Vec<String> {
    let (a, b) = (&old.reports[name][..], &new.reports[name][..]);
    if a == b {
        return vec![];
    }
    if name.starts_with("macro") {
        return vec!["contents differ (withheld)".into()];
    }
    if name.starts_with("layer") || name.starts_with("fn_") {
        return slots(
            |i| slot(a, i) != slot(b, i),
            |i| {
                let (x, y) = (slot(a, i), slot(b, i));
                format!("{x:08x} -> {y:08x}  {} -> {}", binding(x), binding(y))
            },
        );
    }
    if name.starts_with("picture") {
        let rgb = |d: &[u8], i: usize| hex(&d[i * 3..i * 3 + 3]);
        return slots(
            |i| rgb(a, i) != rgb(b, i),
            |i| format!("#{} -> #{}", rgb(a, i), rgb(b, i)),
        );
    }
    match name {
        "actuation" | "release" | "rt_press" | "rt_release" | "dks_top" | "bottom_deadzone" => {
            slots(
                |i| word(a, 2 * i) != word(b, 2 * i),
                |i| {
                    let (x, y) = (word(a, 2 * i), word(b, 2 * i));
                    format!(
                        "{x} -> {y}  ({:.3} -> {:.3} mm)",
                        f64::from(x) / precision(old),
                        f64::from(y) / precision(new)
                    )
                },
            )
        }
        "modes" | "mt_time" | "snap_partner" | "top_deadzone" | "switches" => slots(
            |i| a[i] != b[i],
            |i| format!("{:02x} -> {:02x}", a[i], b[i]),
        ),
        "dks_flags" => {
            let planes = |d: &[u8], i: usize| hex(&[0, 1, 2, 3].map(|p| d[p * 128 + i]));
            slots(
                |i| planes(a, i) != planes(b, i),
                |i| format!("{} -> {}", planes(a, i), planes(b, i)),
            )
        }
        _ => {
            let mut lines = bytes(a, b, name);
            if name == "rgb" || name == "side_rgb" {
                let side = name == "side_rgb";
                lines.push(format!("before   {}", lights(a, side)));
                lines.push(format!("after    {}", lights(b, side)));
            }
            lines
        }
    }
}

pub fn render(old: &Snapshot, new: &Snapshot) -> String {
    let mut out = String::new();
    let (mut compared, mut changed) = (0, 0);
    let mut skipped = vec![];
    if old.id != new.id {
        out.push_str("identity   payload differs, model and revision match\n");
        changed += 1;
    }
    for name in old.reports.keys() {
        if !new.reports.contains_key(name) {
            skipped.push(name.as_str());
            continue;
        }
        compared += 1;
        let lines = group(name, old, new);
        if lines.is_empty() {
            continue;
        }
        changed += 1;
        writeln!(out, "{name}").unwrap();
        for line in lines {
            writeln!(out, "  {line}").unwrap();
        }
        if old.ambiguous.contains(name) != new.ambiguous.contains(name) {
            out.push_str("  One reply matches its request and the other does not, so this read\n");
            out.push_str("  returns device data. Field meaning is not proven by this alone.\n");
        }
    }
    skipped.extend(
        new.reports
            .keys()
            .filter(|k| !old.reports.contains_key(*k))
            .map(String::as_str),
    );
    if changed == 0 {
        out.push_str("No differences.\n");
    }
    writeln!(
        out,
        "\n{compared} report groups compared plus identity, {changed} changed."
    )
    .unwrap();
    if !skipped.is_empty() {
        let total = skipped.len();
        skipped.retain(|name| !name.starts_with("macro"));
        let macros = total - skipped.len();
        writeln!(
            out,
            "NOT compared, present in only one file: {total} groups ({macros} macro slots, {})",
            skipped.join(", ")
        )
        .unwrap();
    }
    let unresolved: Vec<_> = old
        .ambiguous
        .iter()
        .filter(|n| new.ambiguous.contains(n))
        .map(String::as_str)
        .collect();
    if !unresolved.is_empty() {
        writeln!(
            out,
            "Still provisional, both replies match the request: {}",
            unresolved.join(", ")
        )
        .unwrap();
    }
    if old.extended && new.extended && old.reports["profile"][1] != new.reports["profile"][1] {
        out.push_str("Profile index differs. Magnetic settings are read per active profile.\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::{Header, capture, tests::fixture};
    use crate::{Page, Result, packet};

    fn snap(edit: impl Fn(Header, &mut Page)) -> Snapshot {
        let data = capture(|h| -> Result<Page> {
            let mut page = fixture(h)?;
            edit(h, &mut page);
            Ok(page)
        })
        .unwrap();
        Snapshot::parse(&data).unwrap()
    }

    fn echo(h: Header, page: &mut Page) {
        page.copy_from_slice(&packet(h).unwrap()[1..]);
    }

    #[test]
    fn identical_and_symmetric() {
        let a = snap(|_, _| ());
        let b = snap(|h, p| {
            if h[0] == 0x86 {
                p[1] = 5;
            }
        });
        assert!(render(&a, &a).contains("No differences."));
        assert!(render(&a, &b).contains("debounce\n  byte  1  00 -> 05  debounce\n"));
        assert!(render(&b, &a).contains("debounce\n  byte  1  05 -> 00  debounce\n"));
        assert!(render(&a, &b).contains(", 1 changed."));
    }

    #[test]
    fn echo_evidence() {
        let zero = snap(|h, p| {
            if matches!(h[0], 0x84 | 0x89) {
                echo(h, p);
            }
        });
        let mac = snap(|h, p| {
            if matches!(h[0], 0x84 | 0x89) {
                echo(h, p);
            }
            if h[0] == 0x89 {
                p[1] = 1;
            }
        });
        let text = render(&zero, &mac);
        assert!(text.contains("byte  1  00 -> 01  OS"));
        assert!(text.contains("returns device data"));
        assert!(text.contains("both replies match the request: profile\n"));
        // Neither side is an echo here, so no such claim may appear.
        let plain = snap(|_, _| ());
        let changed = snap(|h, p| {
            if h[0] == 0x89 {
                p[1] = 1;
            }
        });
        assert!(!render(&plain, &changed).contains("returns device data"));
    }

    #[test]
    fn positions_and_encodings() {
        let a = snap(|_, _| ());
        let b = snap(|h, p| match h {
            [0x8a, 1, 255, 0, 0] => p[4..8].copy_from_slice(&[0, 0, 0x2a, 0]),
            [0x8c, 2, 255, 1, 0] => p[..2].copy_from_slice(&[0xaa, 0xbb]),
            // Slot 33 is the second LE16 on page 1.
            [0xe5, 0, 1, 1, 0] => p[2..4].copy_from_slice(&[0x2c, 1]),
            // Plane 3 starts at page 6.
            [0xe5, 10, 1, 6, 0] => p[1] = 7,
            [0xe5, 7, 1, 0, 0] => p[1] = 0x80,
            _ => (),
        });
        let text = render(&a, &b);
        for expected in [
            "layer1_bank0\n    1  Esc ",
            "-> 00002a00  ",
            "-> Backspace\n",
            // Byte 64 is green of slot 21.
            "picture2\n   21  D             #008c02 -> #00aabb\n",
            "actuation\n   33  G             0 -> 300  (0.000 -> 3.000 mm)\n",
            "dks_flags\n    1  Esc           00000000 -> 00000007\n",
            "modes\n    1  Esc           00 -> 80\n",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in\n{text}");
        }
    }

    #[test]
    fn macro_contents_never_reach_output() {
        let with = |fill: u8| {
            snap(move |h, p| {
                if h[..2] == [0x8b, 7] {
                    p.fill(fill);
                }
            })
        };
        let (a, b, c) = (with(4), with(5), with(0x1e));
        let text = render(&a, &b);
        assert!(text.contains("macro7\n  contents differ (withheld)\n"));
        // Output must not depend on what the macro holds.
        assert_eq!(text, render(&a, &c));
        assert_eq!(text, render(&c, &b));
    }

    #[test]
    fn legacy_file_reports_uncompared_groups() {
        let full = snap(|_, _| ());
        let mut old = snap(|_, _| ());
        old.extended = false;
        old.reports.retain(|name, _| {
            name.starts_with("layer")
                || name.starts_with("fn_")
                || ["profile", "rgb"].contains(&&name[..])
        });
        for text in [render(&old, &full), render(&full, &old)] {
            assert!(text.contains("20 report groups compared"));
            assert!(text.contains("NOT compared, present in only one file: 76 groups (50 macro slots, "));
            assert!(text.contains("side_rgb"));
        }
    }
}

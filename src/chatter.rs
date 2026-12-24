//! Passive double-press detector on the kernel's key events. It never opens
//! the vendor interface. Only suspicious pairs are kept, never typed text.
use crate::Result;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs::{self, File};
use std::io::{Error, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Release to re-press. Fixed before any measurement was made.
const SUSPECT_US: i64 = 40_000;
/// Fast, but reachable by deliberate double taps.
const FAST_US: i64 = 100_000;
const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const SYN_DROPPED: u16 = 3;

#[derive(Clone, Copy)]
struct Event {
    us: i64,
    kind: u16,
    code: u16,
    value: i32,
}

/// struct input_event on 64-bit Linux.
fn decode(raw: &[u8; 24]) -> Event {
    let long = |i: usize| i64::from_ne_bytes(raw[i..i + 8].try_into().unwrap());
    Event {
        us: long(0) * 1_000_000 + long(8),
        kind: u16::from_ne_bytes([raw[16], raw[17]]),
        code: u16::from_ne_bytes([raw[18], raw[19]]),
        value: i32::from_ne_bytes(raw[20..24].try_into().unwrap()),
    }
}

#[derive(Default)]
struct Key {
    down: Option<i64>,
    /// Release time and how long that press was held.
    last: Option<(i64, i64)>,
}

#[derive(Default)]
struct Detector {
    keys: BTreeMap<(usize, u16), Key>,
    presses: usize,
    fast: usize,
    dropped: usize,
    /// Key code, gap and the hold before it, in microseconds.
    suspects: Vec<(u16, i64, i64)>,
}

impl Detector {
    fn feed(&mut self, source: usize, e: Event) {
        if e.kind == EV_SYN && e.code == SYN_DROPPED {
            // Events were lost, so earlier state cannot be trusted.
            self.dropped += 1;
            self.keys.clear();
            return;
        }
        // Mouse buttons start at 0x100. Value 2 is the kernel's own repeat.
        if e.kind != EV_KEY || e.code >= 0x100 {
            return;
        }
        let key = self.keys.entry((source, e.code)).or_default();
        match e.value {
            1 => {
                self.presses += 1;
                key.down = Some(e.us);
                if let Some((released, held)) = key.last.take() {
                    let gap = e.us - released;
                    if (0..=SUSPECT_US).contains(&gap) {
                        self.suspects.push((e.code, gap, held));
                    } else if (0..=FAST_US).contains(&gap) {
                        self.fast += 1;
                    }
                }
            }
            0 => {
                if let Some(down) = key.down.take() {
                    key.last = Some((e.us, e.us - down));
                }
            }
            _ => (),
        }
    }

    fn report(&self) -> String {
        let ms = |us: i64| us as f64 / 1000.;
        let mut out = format!("{} key presses seen\n", self.presses);
        if self.dropped > 0 {
            writeln!(out, "WARNING: events lost {} times", self.dropped).unwrap();
        }
        writeln!(
            out,
            "{} suspected double presses (re-pressed within {:.0} ms)",
            self.suspects.len(),
            ms(SUSPECT_US)
        )
        .unwrap();
        let mut by_key: BTreeMap<u16, Vec<(i64, i64)>> = BTreeMap::new();
        for &(code, gap, held) in &self.suspects {
            by_key.entry(code).or_default().push((gap, held));
        }
        for (code, hits) in by_key {
            let list: Vec<_> = hits
                .iter()
                .map(|&(gap, held)| format!("gap {:.1} after {:.1} held", ms(gap), ms(held)))
                .collect();
            let name = key_name(code);
            writeln!(out, "  {name:<10} {}x  {}", hits.len(), list.join(", ")).unwrap();
        }
        writeln!(
            out,
            "{} fast repeats up to {:.0} ms, possibly deliberate",
            self.fast,
            ms(FAST_US)
        )
        .unwrap();
        out
    }
}

/// Linux key codes for the keys on this board.
fn key_name(code: u16) -> String {
    const MAIN: [&str; 58] = [
        "Esc", "1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "=", "Backspace", "Tab", "Q",
        "W", "E", "R", "T", "Y", "U", "I", "O", "P", "[", "]", "Enter", "L Ctrl", "A", "S", "D",
        "F", "G", "H", "J", "K", "L", ";", "Quote", "Grave", "L Shift", "Backslash", "Z", "X", "C",
        "V", "B", "N", "M", ",", ".", "/", "R Shift", "Keypad *", "L Alt", "Space", "Caps Lock",
    ];
    let name = match code {
        1..=58 => MAIN[usize::from(code) - 1],
        97 => "R Ctrl",
        100 => "R Alt",
        103 => "Up",
        104 => "Page Up",
        105 => "Left",
        106 => "Right",
        108 => "Down",
        109 => "Page Down",
        110 => "Insert",
        111 => "Delete",
        125 => "L Super",
        _ => return format!("code {code}"),
    };
    name.into()
}

/// Event nodes under every interface of the keyboard's USB device.
fn event_nodes(hid: &Path) -> Result<Vec<PathBuf>> {
    let usb = hid
        .ancestors()
        .nth(2)
        .ok_or_else(|| Error::other("Unexpected sysfs layout"))?;
    let mut nodes = vec![];
    for entry in fs::read_dir("/sys/class/input")? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with("event") && entry.path().canonicalize()?.starts_with(usb)
        {
            nodes.push(Path::new("/dev/input").join(name));
        }
    }
    if nodes.is_empty() {
        return Err(Error::other("No input devices found for the keyboard"));
    }
    Ok(nodes)
}

pub fn run(hid: &Path, length: Duration) -> Result<String> {
    let (tx, rx) = mpsc::channel();
    for (source, node) in event_nodes(hid)?.into_iter().enumerate() {
        let mut file = File::open(&node).map_err(|e| {
            Error::new(e.kind(), format!("{}: {e}. Are you in the input group?", node.display()))
        })?;
        let tx = tx.clone();
        // Readers block until the process exits.
        std::thread::spawn(move || {
            let mut raw = [0; 24];
            loop {
                let item = file.read_exact(&mut raw).map(|()| (source, decode(&raw)));
                let stop = item.is_err();
                if tx.send(item).is_err() || stop {
                    return;
                }
            }
        });
    }
    let mut detector = Detector::default();
    let end = Instant::now() + length;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(Ok((source, event))) => detector.feed(source, event),
            Ok(Err(e)) => return Err(Error::other(format!("Keyboard went away: {e}"))),
            Err(_) => break,
        }
    }
    Ok(detector.report())
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: u16 = 49;

    fn feed(events: &[(i64, u16, i32)]) -> Detector {
        let mut d = Detector::default();
        for &(us, code, value) in events {
            let kind = EV_KEY;
            d.feed(0, Event { us, kind, code, value });
        }
        d
    }

    #[test]
    fn finds_short_gaps_only() {
        let d = feed(&[(0, N, 1), (60_000, N, 0), (68_000, N, 1), (90_000, N, 0)]);
        assert_eq!(d.suspects, [(N, 8_000, 60_000)]);
        let text = d.report();
        assert!(text.contains("2 key presses") && text.contains("1 suspected"));
        assert!(text.contains("N          1x  gap 8.0 after 60.0 held"));
        // Both sides of each threshold.
        for (gap, suspects, fast) in [
            (40_000, 1, 0),
            (40_001, 0, 1),
            (100_000, 0, 1),
            (100_001, 0, 0),
        ] {
            let d = feed(&[(0, N, 1), (50_000, N, 0), (50_000 + gap, N, 1)]);
            assert_eq!((d.suspects.len(), d.fast), (suspects, fast), "{gap}");
        }
    }

    #[test]
    fn ignores_repeat_other_keys_and_buttons() {
        let held = feed(&[(0, N, 1), (500_000, N, 2), (530_000, N, 2), (560_000, N, 0)]);
        assert!(held.suspects.is_empty() && held.fast == 0 && held.presses == 1);
        // Fast rolls across different keys are normal typing.
        let roll = feed(&[(0, N, 1), (9_000, 50, 1), (10_000, N, 0), (12_000, 50, 0)]);
        assert!(roll.suspects.is_empty());
        let click = feed(&[(0, 0x110, 1), (5_000, 0x110, 0), (9_000, 0x110, 1)]);
        assert!(click.presses == 0 && click.suspects.is_empty());
    }

    #[test]
    fn lost_events_are_reported_and_reset_state() {
        let mut d = feed(&[(0, N, 1), (50_000, N, 0)]);
        let drop = Event { us: 51_000, kind: EV_SYN, code: SYN_DROPPED, value: 0 };
        d.feed(0, drop);
        d.feed(0, Event { us: 55_000, kind: EV_KEY, code: N, value: 1 });
        assert!(d.suspects.is_empty());
        assert!(d.report().contains("WARNING: events lost 1 times"));
    }

    #[test]
    fn decodes_kernel_events_and_names() {
        let mut raw = [0; 24];
        raw[..8].copy_from_slice(&3i64.to_ne_bytes());
        raw[8..16].copy_from_slice(&250_000i64.to_ne_bytes());
        raw[16..18].copy_from_slice(&1u16.to_ne_bytes());
        raw[18..20].copy_from_slice(&N.to_ne_bytes());
        raw[20..].copy_from_slice(&1i32.to_ne_bytes());
        let e = decode(&raw);
        assert_eq!((e.us, e.kind, e.code, e.value), (3_250_000, 1, N, 1));
        // From linux/input-event-codes.h.
        for (code, name) in [(1, "Esc"), (14, "Backspace"), (16, "Q"), (28, "Enter"), (30, "A"),
            (42, "L Shift"), (44, "Z"), (57, "Space"), (58, "Caps Lock"), (111, "Delete")]
        {
            assert_eq!(key_name(code), name);
        }
    }
}

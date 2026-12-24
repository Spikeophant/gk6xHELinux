//! Key names, assignable actions and the offline remap preview.
use crate::decode::{binding, position, slot};
use crate::layout::BASE;
use crate::snapshot::Snapshot;
use crate::{Page, Result};
use std::fmt::Write;
use std::io::Error;

/// Enter and Fn stay as they are, so the keyboard can always be put right.
const PROTECTED: [u32; 2] = [0x0000_2800, 0x0a01_0000];
/// The vendor map has Insert here. This board has no such key.
const NO_KEY: usize = 85;
/// Media keys as sent on the wire: next, previous, play/pause, mute, up, down.
const MEDIA: [u32; 6] = [0xb5, 0xb6, 0xcd, 0xe2, 0xe9, 0xea];
/// Unused, so key-test writes here. key-set writes layer 0, the one in use.
pub const TEST_LAYER: u8 = 3;
pub const MAIN_LAYER: u8 = 0;

/// Empty, one plain key or modifier, or one media key.
pub fn actions() -> impl Iterator<Item = u32> {
    let plain = (4..=82).chain([101]).chain(104..=115).chain(224..=231);
    let media = MEDIA.iter().map(|n| 0x0300_0000 | n << 8);
    std::iter::once(0).chain(plain.map(|n: u32| n << 8)).chain(media)
}

pub fn is_target(i: usize) -> bool {
    i <= 92 && i != NO_KEY && BASE[i] != 0 && !PROTECTED.contains(&BASE[i])
}

/// Case, spaces and dashes do not matter, except for the - key itself.
fn normal(name: &str) -> String {
    let short: String = name.to_lowercase().chars().filter(|c| !" -_".contains(*c)).collect();
    let short = if short.is_empty() { name.trim().to_string() } else { short };
    match short.as_str() {
        "escape" => "esc",
        "caps" => "capslock",
        "minus" => "-",
        "equal" | "equals" => "=",
        "ctrl" | "leftctrl" => "lctrl",
        "shift" | "leftshift" => "lshift",
        "alt" | "leftalt" => "lalt",
        "super" | "win" | "leftsuper" => "lsuper",
        "rightctrl" => "rctrl",
        "rightshift" => "rshift",
        "rightalt" => "ralt",
        "play" | "playpause" => "play/pause",
        "next" => "nexttrack",
        "previous" | "prev" => "previoustrack",
        "none" | "disabled" | "off" => "empty",
        other => other,
    }
    .into()
}

pub fn target(name: &str) -> Result<usize> {
    let wanted = normal(name);
    if let Some(i) = (0..=92).find(|&i| is_target(i) && normal(&position(i)) == wanted) {
        return Ok(i);
    }
    let protected = PROTECTED.iter().any(|&v| normal(&binding(v)) == wanted);
    Err(Error::other(if protected {
        format!("{name} is protected and cannot be changed")
    } else {
        format!("No key called {name}")
    }))
}

pub fn action(name: &str) -> Result<u32> {
    let wanted = normal(name);
    actions()
        .find(|&v| normal(&binding(v)) == wanted)
        .ok_or_else(|| Error::other(format!("No action called {name}")))
}

/// KEY=ACTION. For the = key itself, write equal.
fn parse_change(text: &str) -> Result<(usize, u32)> {
    let (key, value) = text
        .split_once('=')
        .ok_or_else(|| Error::other(format!("Expected KEY=ACTION, got {text}")))?;
    Ok((target(key)?, action(value)?))
}

/// At least one change, and no key twice.
pub fn parse_changes(args: &[String]) -> Result<Vec<(usize, u32)>> {
    let mut changes: Vec<(usize, u32)> = vec![];
    for text in args {
        let (i, value) = parse_change(text)?;
        if changes.iter().any(|c| c.0 == i) {
            return Err(Error::other(format!("{} is listed twice", position(i))));
        }
        changes.push((i, value));
    }
    if changes.is_empty() {
        return Err(Error::other("Expected at least one KEY=ACTION"));
    }
    Ok(changes)
}

/// The key-set command for these changes, quoted for fish and bash.
pub fn command(changes: &[(usize, u32)]) -> String {
    let mut out = String::from("target/debug/gk68 key-set");
    for &(i, value) in changes {
        // The = key needs its name, because = separates key and action.
        let key = position(i);
        let key = if key == "=" { "equal" } else { &key };
        let value = if value == 0 { "none".into() } else { binding(value) };
        write!(out, " \"{key}={value}\"").unwrap();
    }
    out
}

/// Something to type that uses none of the changed keys.
pub fn phrase(changed: &[usize]) -> Result<&'static str> {
    let free = |c: char| {
        let name = if c == ' ' { "Space".into() } else { c.to_string() };
        target(&name).is_ok_and(|i| !changed.contains(&i))
    };
    let mut choices = ["quick brown fox", "keep it", "yes", "good", "map", "1234", "5678"].iter();
    choices.find(|p| p.chars().all(free)).copied().ok_or_else(|| {
        Error::other("Too many letters change at once to confirm by typing. Change fewer keys")
    })
}

/// A one-key 0a request. The private field makes `new` the only source.
pub struct KeyFrame([u8; 64]);

impl KeyFrame {
    pub fn new(layer: u8, i: usize, value: u32) -> Result<Self> {
        if layer != TEST_LAYER && layer != MAIN_LAYER {
            return Err(Error::other("Only layers 0 and 3 may be written"));
        }
        if !is_target(i) || !actions().any(|v| v == value) {
            return Err(Error::other("Key or action not allowed"));
        }
        let mut out: Page = [0; 64];
        out[..6].copy_from_slice(&[0x0a, layer, i as u8, 0, 0, 1]);
        out[7] = !out[..7].iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
        out[8..12].copy_from_slice(&value.to_be_bytes());
        Ok(Self(out))
    }

    pub fn bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

pub fn preview(s: &Snapshot, args: &[String]) -> Result<String> {
    let (layer, changes) = match args {
        [flag, n, rest @ ..] if flag == "--layer" => {
            let layer = n.parse().ok().filter(|n| *n < 4u8);
            (layer.ok_or_else(|| Error::other("Layer is 0 to 3"))?, rest)
        }
        rest => (0, rest),
    };
    let changes = parse_changes(changes)?;
    let data = &s.reports[&format!("layer{layer}_bank0")];
    let mut out = format!("Layer {layer}   offline preview, nothing is sent\n");
    let mut after: Vec<u32> = (0..128).map(|i| slot(data, i)).collect();
    for &(i, value) in &changes {
        let same = if after[i] == value { "   (no change)" } else { "" };
        let from = binding(after[i]);
        writeln!(out, "  {:<14} {from} -> {}{same}", position(i), binding(value)).unwrap();
        after[i] = value;
    }
    // Say so when a change leaves a function with no key at all.
    for (i, _) in changes {
        let lost = slot(data, i);
        if lost != 0 && !after.contains(&lost) {
            writeln!(out, "  Note: no key on this layer sends {} any more", binding(lost)).unwrap();
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::{capture, tests::fixture};

    fn preview_of(args: &[&str]) -> Result<String> {
        let base: Vec<u8> = BASE.iter().flat_map(|v| v.to_be_bytes()).collect();
        let snap = Snapshot::parse(&capture(|h| {
            if h[0] == 0x8a && h[4] == 0 {
                let start = usize::from(h[3]) * 64;
                return Ok(base[start..start + 64].try_into().unwrap());
            }
            fixture(h)
        })?)?;
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        preview(&snap, &args)
    }

    #[test]
    fn names_are_unique_and_round_trip() {
        let mut names = std::collections::HashSet::new();
        for v in actions() {
            assert!(names.insert(normal(&binding(v))), "{}", binding(v));
            assert_eq!(action(&binding(v)).unwrap(), v);
        }
        let targets: Vec<_> = (0..128).filter(|&i| is_target(i)).collect();
        assert_eq!(targets.len(), 68);
        for i in targets {
            assert_eq!(target(&position(i)).unwrap(), i);
            // Every default must be writable, or it could not be restored.
            assert!(actions().any(|v| v == BASE[i]), "{}", position(i));
        }
        assert_eq!((target("caps").unwrap(), target("knob-press").unwrap()), (3, 92));
        assert_eq!((action("escape").unwrap(), action("-").unwrap()), (0x2900, 0x2d00));
        assert_eq!(action("play").unwrap(), 0x0300_cd00);
        assert!(target("enter").unwrap_err().to_string().contains("protected"));
        assert!(target("FN").unwrap_err().to_string().contains("protected"));
        for bad in ["insert", "", "unmapped", "nope"] {
            assert!(target(bad).is_err(), "{bad}");
        }
        for bad in ["fn", "bluetooth1", "", "hid0x32", "winlock"] {
            assert!(action(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn frames_are_limited() {
        let f = KeyFrame::new(3, 3, 0x2900).unwrap();
        assert_eq!(f.bytes()[..12], [0x0a, 3, 3, 0, 0, 1, 0, 0xee, 0, 0, 0x29, 0]);
        assert!(f.bytes()[12..].iter().all(|&b| b == 0));
        for (layer, i, value) in [
            (1, 3, 0x2900),
            (2, 3, 0x2900),
            (0, 81, 0x2900),
            (0, 65, 0x2900),
            (4, 3, 0x2900),
            (3, 81, 0x2900),
            (3, 65, 0x2900),
            (3, 85, 0x2900),
            (3, 0, 0x2900),
            (3, 200, 0x2900),
            (3, 3, 0x0e00_0000),
            (3, 3, 0x0900_0000),
        ] {
            assert!(KeyFrame::new(layer, i, value).is_err(), "{layer} {i} {value:x}");
        }
    }

    #[test]
    fn command_reads_back_as_the_same_changes() {
        for i in (0..128).filter(|&i| is_target(i)) {
            for value in actions() {
                let text = command(&[(i, value)]);
                let arg = text.strip_prefix("target/debug/gk68 key-set \"").unwrap();
                let arg = arg.strip_suffix('"').unwrap();
                assert!(!arg.contains(['"', '$', '\\', '`', '!']), "{arg}");
                assert_eq!(parse_changes(&[arg.into()]).unwrap(), [(i, value)], "{arg}");
            }
        }
    }

    #[test]
    fn phrase_avoids_changed_keys() {
        assert_eq!(phrase(&[3, 92]).unwrap(), "quick brown fox");
        let q = target("q").unwrap();
        assert_eq!(phrase(&[q]).unwrap(), "keep it");
        assert_eq!(phrase(&[target("space").unwrap()]).unwrap(), "yes");
        let all: Vec<_> = (0..128).filter(|&i| is_target(i)).collect();
        assert!(phrase(&all).is_err());
    }

    #[test]
    fn preview_text() {
        let text = preview_of(&["caps=esc", "knob press=play"]).unwrap();
        assert!(text.contains("Caps Lock      Caps Lock -> Esc\n"));
        assert!(text.contains("Mute -> Play/pause\n"));
        assert!(text.contains("no key on this layer sends Caps Lock any more"));
        // A swap loses nothing.
        let text = preview_of(&["--layer", "2", "caps=esc", "esc=caps"]).unwrap();
        assert!(text.starts_with("Layer 2") && !text.contains("Note"));
        assert!(preview_of(&["a=a"]).unwrap().contains("(no change)"));
        for bad in [&["a"][..], &[], &["a=b", "a=c"], &["enter=a"], &["--layer", "4", "a=b"]] {
            assert!(preview_of(bad).is_err());
        }
    }
}

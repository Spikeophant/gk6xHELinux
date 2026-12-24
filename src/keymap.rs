//! Key names, assignable actions and the offline remap preview.
use crate::decode::{binding, position, slot};
use crate::layout::{BASE, MAC, WIN};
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

/// Empty, one plain key or modifier, or one media key.
pub fn actions() -> impl Iterator<Item = u32> {
    let plain = (4..=82).chain([101]).chain(104..=115).chain(224..=231);
    let media = MEDIA.iter().map(|n| 0x0300_0000 | n << 8);
    std::iter::once(0).chain(plain.map(|n: u32| n << 8)).chain(media)
}

/// Win lock, battery check, power save, effect groups, brightness, speed, cycle color.
/// All sit in this board's factory Fn maps. Wireless, mode switches and codes
/// without a known meaning are left out.
const FN_ONLY: [u32; 10] = [
    0x0a03_0000, 0x0a08_0000, 0x0a0c_0000, 0x0d01_0400, 0x0d01_0500, 0x0d02_0100, 0x0d02_0200, 0x0d03_0100, 0x0d03_0200,
    0x0d05_0100,
];

/// What may go on any Fn combo.
pub fn fn_actions() -> impl Iterator<Item = u32> {
    actions().chain(FN_ONLY)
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

fn factory_fn(os: u8) -> Result<&'static [u32; 128]> {
    match os {
        FN_WIN => Ok(&WIN),
        FN_MAC => Ok(&MAC),
        _ => Err(Error::other("Only the Windows and Mac Fn maps may be written")),
    }
}

/// KEY=ACTION. For the = key itself, write equal.
fn parse_change(text: &str, action: &impl Fn(usize, &str) -> Result<u32>) -> Result<(usize, u32)> {
    let (key, value) = text
        .split_once('=')
        .ok_or_else(|| Error::other(format!("Expected KEY=ACTION, got {text}")))?;
    let i = target(key)?;
    Ok((i, action(i, value)?))
}

/// At least one change, and no key twice.
pub fn parse_changes(args: &[String]) -> Result<Vec<(usize, u32)>> {
    parse_with(args, |_, name| action(name))
}

/// The same for an Fn map. A key also takes the name of its own factory combo.
pub fn parse_fn_changes(os: u8, args: &[String]) -> Result<Vec<(usize, u32)>> {
    let factory = factory_fn(os)?;
    parse_with(args, |i, name| {
        let wanted = normal(name);
        fn_actions()
            .chain([factory[i]])
            .find(|&v| normal(&binding(v)) == wanted)
            .ok_or_else(|| Error::other(format!("No Fn action called {name}")))
    })
}

fn parse_with(
    args: &[String],
    action: impl Fn(usize, &str) -> Result<u32>,
) -> Result<Vec<(usize, u32)>> {
    let mut changes: Vec<(usize, u32)> = vec![];
    for text in args {
        let (i, value) = parse_change(text, &action)?;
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
    command_line("key-set", changes)
}

pub fn fn_command(os: u8, changes: &[(usize, u32)]) -> String {
    command_line(if os == FN_MAC { "fn-set --mac" } else { "fn-set" }, changes)
}

fn command_line(name: &str, changes: &[(usize, u32)]) -> String {
    let mut out = format!("target/debug/gk68 {name}");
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
    phrase_from(free)
}

/// Something to type with the letters that `free` allows.
pub(crate) fn phrase_from(free: impl Fn(char) -> bool) -> Result<&'static str> {
    let mut choices = ["quick brown fox", "keep it", "yes", "good", "map", "1234", "5678"].iter();
    choices.find(|p| p.chars().all(&free)).copied().ok_or_else(|| {
        Error::other("Too many letters change at once to confirm by typing. Change fewer keys")
    })
}

/// The assignment that plays a macro slot once.
pub fn play(slot: u8) -> Result<u32> {
    if slot >= crate::live_macro::SLOTS {
        return Err(Error::other("No such macro slot"));
    }
    Ok(0x0900_0000 | u32::from(slot) << 8)
}

/// A one-key 0a request. The private field makes `new` the only source.
pub struct KeyFrame([u8; 64]);

impl KeyFrame {
    /// The layer must also be the active one when this is sent.
    pub fn new(layer: u8, i: usize, value: u32) -> Result<Self> {
        if layer > 3 {
            return Err(Error::other("Layers are 0 to 3"));
        }
        if !is_target(i) || !actions().any(|v| v == value) {
            return Err(Error::other("Key or action not allowed"));
        }
        Ok(Self::build(layer, i, value))
    }

    fn build(layer: u8, i: usize, value: u32) -> Self {
        let mut out: Page = [0; 64];
        out[..6].copy_from_slice(&[0x0a, layer, i as u8, 0, 0, 1]);
        out[7] = !out[..7].iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
        out[8..12].copy_from_slice(&value.to_be_bytes());
        Self(out)
    }

    pub fn bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

/// Fn maps by the number used on the wire.
pub const FN_WIN: u8 = 0;
pub const FN_MAC: u8 = 1;

/// A one-combo 10 request. The private field makes `new` the only source.
pub struct FnFrame([u8; 64]);

impl FnFrame {
    /// An action, or what the vendor map has on this key, so it can go back.
    pub fn new(os: u8, i: usize, value: u32) -> Result<Self> {
        let factory = factory_fn(os)?;
        if !is_target(i) || (value != factory[i] && !fn_actions().any(|v| v == value)) {
            return Err(Error::other("Fn combo or action not allowed"));
        }
        Ok(Self::build(os, i, value))
    }

    /// Plays a macro slot once. For macro-test, on empty combos for Mac only.
    pub fn play(os: u8, i: usize, slot: u8) -> Result<Self> {
        if os != FN_MAC || !is_target(i) || MAC[i] != 0 {
            return Err(Error::other("Macros go on empty Mac combos only for now"));
        }
        Ok(Self::build(os, i, play(slot)?))
    }

    fn build(os: u8, i: usize, value: u32) -> Self {
        let mut out: Page = [0; 64];
        // Byte 2 is the profile. Reads of these maps use 0 as well.
        out[..4].copy_from_slice(&[0x10, os, 0, i as u8]);
        out[7] = !out[..7].iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
        out[8..12].copy_from_slice(&value.to_be_bytes());
        Self(out)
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
            (1, 81, 0x2900),
            (2, 65, 0x2900),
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
    fn fn_frames_are_limited() {
        let f = FnFrame::new(FN_MAC, 9, 0x2900).unwrap();
        assert_eq!(f.bytes()[..12], [0x10, 1, 0, 9, 0, 0, 0, 0xe5, 0, 0, 0x29, 0]);
        assert!(f.bytes()[12..].iter().all(|&b| b == 0));
        for i in (0..128).filter(|&i| is_target(i)) {
            // Every factory combo can go back, but only onto its own key.
            assert!(FnFrame::new(FN_WIN, i, WIN[i]).is_ok() && FnFrame::new(FN_MAC, i, MAC[i]).is_ok());
        }
        // Fn+Z may hold wireless pairing again, but no other key may get it.
        assert!(FnFrame::new(FN_WIN, 16, 0x0e00_0000).is_ok());
        for (os, i, value) in [
            (2, 9, 0x2900),
            (0, 9, 0x0e00_0000),
            (0, 9, 0x0a02_0000),
            (0, 9, 0x0a05_0100),
            (0, 9, 0x0d01_0600),
            (0, 81, 0x2900),
            (0, 65, 0x2900),
            (0, 85, 0x2900),
            (0, 200, 0x2900),
        ] {
            assert!(FnFrame::new(os, i, value).is_err(), "{os} {i} {value:x}");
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
    fn fn_commands_read_back_too() {
        let mut names = std::collections::HashSet::new();
        assert!(fn_actions().all(|v| names.insert(normal(&binding(v)))));
        for (os, factory) in [(FN_WIN, &WIN), (FN_MAC, &MAC)] {
            for i in (0..128).filter(|&i| is_target(i)) {
                for value in fn_actions().chain([factory[i]]) {
                    let text = fn_command(os, &[(i, value)]);
                    let start = if os == FN_MAC { "fn-set --mac" } else { "fn-set" };
                    let arg = text.strip_prefix(&format!("target/debug/gk68 {start} \"")).unwrap();
                    let arg = arg.strip_suffix('"').unwrap();
                    assert!(!arg.contains(['"', '$', '\\', '`', '!']), "{arg}");
                    assert_eq!(parse_fn_changes(os, &[arg.into()]).unwrap(), [(i, value)], "{arg}");
                    assert!(FnFrame::new(os, i, value).is_ok());
                }
            }
        }
        for bad in ["a=bluetooth1", "a=macmode", "enter=a", "fn=a", "a=reset"] {
            assert!(parse_fn_changes(FN_WIN, &[bad.into()]).is_err(), "{bad}");
        }
        // Lighting keys belong on Fn combos only.
        assert!(parse_changes(&["a=brightness+".into()]).is_err());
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

//! Macros as this keyboard stores them, 512 bytes each. They play once: the other
//! two modes end only on the right key event. The format is from GK6X (MIT). In the
//! firmware of wgwoods' notes a finished macro lets go of all keys it pressed.
//! Errors never show what is in a macro.
use super::crc;
use crate::{Result, keymap};
use serde_json::Value;
use std::io::Error;

const SIZE: usize = 512;
/// The firmware looks through 128, but this is plenty.
const MOST: usize = 32;
/// Keys going down or up in one macro.
const ACTIONS: usize = 63;
/// Milliseconds between them.
const WAIT: u8 = 10;
const DOWN: u8 = 1;
const UP: u8 = 2;
const KEY: u8 = 1;
const DELAY: u8 = 3;
const SHIFT: u8 = 2;

/// HID usage, or 0 for modifiers alone, and modifier bits.
pub(super) type Press = (u8, u8);

/// What a key does that plays macro `id`.
pub(super) fn play(id: usize) -> Result<u32> {
    if id >= MOST {
        return Err(Error::other(format!("Only {MOST} macros fit")));
    }
    Ok(0x0a01_0000 | id as u32)
}

/// A character on a US keyboard.
fn character(c: char) -> Option<Press> {
    const PLAIN: &str = "\n\u{1b}\u{8}\t -=[]\\\u{0};'`,./";
    const SHIFTED: &str = "!@#$%^&*()";
    const UPPER: &str = "_+{}|\u{0}:\"~<>?";
    let at = |list: &str| list.chars().position(|other| other == c && c != '\0').map(|n| n as u8);
    match c {
        'a'..='z' => Some((c as u8 - b'a' + 4, 0)),
        'A'..='Z' => Some((c as u8 - b'A' + 4, SHIFT)),
        '1'..='9' => Some((c as u8 - b'1' + 0x1e, 0)),
        '0' => Some((0x27, 0)),
        // Escape and Backspace are not text.
        '\u{1b}' | '\u{8}' => None,
        _ => at(PLAIN)
            .map(|n| (0x28 + n, 0))
            .or_else(|| at(SHIFTED).map(|n| (0x1e + n, SHIFT)))
            .or_else(|| at(UPPER).map(|n| (0x2d + n, SHIFT))),
    }
}

/// Keys pressed together, such as lctrl+c. For + itself use lshift+equal.
fn chord(text: &str) -> Option<Press> {
    let mut press = (0, 0);
    for name in text.split('+') {
        match keymap::action(name).ok()?.to_be_bytes() {
            [0, 0, usage @ 0xe0..=0xe7, 0] => press.1 |= 1 << (usage - 0xe0),
            [0, 0, usage, 0] if usage != 0 && press.0 == 0 => press.0 = usage,
            _ => return None,
        }
    }
    Some(press)
}

fn presses(name: &str, what: &Value) -> Result<Vec<Press>> {
    let bad = |why: String| Error::other(format!("Macro {name}: {why}"));
    let form = || bad(r#"expected {"type": TEXT} or {"press": ["lctrl+c", ...]}"#.into());
    let all = what.as_object().filter(|w| w.len() == 1).ok_or_else(form)?;
    let out: Vec<_> = if let Some(text) = all.get("type").and_then(Value::as_str) {
        let each = text.chars().enumerate();
        each.map(|(n, c)| character(c).ok_or_else(|| bad(format!("character {} is not on a US keyboard", n + 1))))
            .collect::<Result<_>>()?
    } else if let Some(steps) = all.get("press").and_then(Value::as_array) {
        let each = steps.iter().enumerate();
        each.map(|(n, step)| {
            let press = step.as_str().and_then(chord);
            press.ok_or_else(|| bad(format!("step {} is not one key with modifiers", n + 1)))
        })
        .collect::<Result<_>>()?
    } else {
        return Err(form());
    };
    if out.is_empty() || out.len() * 2 > ACTIONS {
        return Err(bad(format!("must have 1 to {} key presses, not {}", ACTIONS / 2, out.len())));
    }
    Ok(out)
}

/// Each key goes down, waits, comes up and waits, except after the last.
fn image(id: usize, presses: &[Press]) -> Vec<u8> {
    let mut steps = vec![];
    for &(key, modifiers) in presses {
        for way in [DOWN, UP] {
            steps.extend([key, modifiers, way, KEY]);
            steps.extend([WAIT, 0, 0, DELAY]);
        }
    }
    steps.truncate(steps.len() - 4);
    let mut out = vec![0xaa, 0x55];
    out.extend(crc(&steps).to_le_bytes());
    // Number of steps, id, play as often as said, once.
    out.extend([(steps.len() / 4) as u8, id as u8, 1, 1]);
    out.extend(steps);
    out.resize(SIZE, 0);
    out
}

/// All macros. The number of each is its place here.
pub(super) fn all(named: &[(&String, &Value)]) -> Result<Vec<Vec<Press>>> {
    let each = named.iter().enumerate();
    each.map(|(id, (name, what))| play(id).and_then(|_| presses(name, what))).collect()
}

pub(super) fn table(macros: &[Vec<Press>]) -> Vec<u8> {
    macros.iter().enumerate().flat_map(|(id, presses)| image(id, presses)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn characters_of_a_us_keyboard() {
        let all = [
            ('a', 0x04, 0), ('Z', 0x1d, 2), ('1', 0x1e, 0), ('0', 0x27, 0), ('!', 0x1e, 2), (')', 0x27, 2),
            ('\n', 0x28, 0), ('\t', 0x2b, 0), (' ', 0x2c, 0), ('-', 0x2d, 0), ('=', 0x2e, 0), ('_', 0x2d, 2),
            ('+', 0x2e, 2), ('[', 0x2f, 0), ('}', 0x30, 2), ('\\', 0x31, 0), ('|', 0x31, 2), (';', 0x33, 0),
            (':', 0x33, 2), ('\'', 0x34, 0), ('"', 0x34, 2), ('`', 0x35, 0), ('~', 0x35, 2), (',', 0x36, 0),
            ('<', 0x36, 2), ('.', 0x37, 0), ('/', 0x38, 0), ('?', 0x38, 2),
        ];
        for (c, usage, modifiers) in all {
            assert_eq!(character(c), Some((usage, modifiers)), "{c}");
        }
        assert!((' '..='~').all(|c| character(c).is_some()));
        assert!(['é', '\0', '\u{1b}', '\u{8}'].iter().all(|c| character(*c).is_none()));
    }

    #[test]
    fn the_stored_format() {
        let press = presses("x", &json!({"press": ["lctrl+c"]})).unwrap();
        let image = image(3, &press);
        assert_eq!(image.len(), 512);
        assert_eq!((&image[..2], &image[4..8]), (&[0xaa, 0x55][..], &[3, 3, 1, 1][..]));
        assert_eq!(image[8..20], [6, 1, 1, 1, 10, 0, 0, 3, 6, 1, 2, 1]);
        assert!(image[20..].iter().all(|b| *b == 0));
        assert_eq!(image[2..4], crc(&image[8..20]).to_le_bytes());
    }

    #[test]
    fn only_what_fits() {
        let text = |n: usize| presses("x", &json!({"type": "a".repeat(n)}));
        assert!(text(0).is_err() && text(31).is_ok() && text(32).is_err());
        assert_eq!(image(0, &text(31).unwrap())[4], 123);
        assert!(play(31).is_ok() && play(32).is_err());
        assert_eq!(chord("lsuper"), Some((0, 8)));
        assert!(chord("a+b").is_none() && chord("mute").is_none() && chord("none").is_none());
    }
}

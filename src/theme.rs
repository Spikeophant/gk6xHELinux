//! Per-key themes for the custom picture slots: parsing, encoding and preview.
//! This module does no I/O. Only live_theme sends a PictureFrame.
use crate::decode::position;
use crate::hex;
use crate::layout::BASE;
use crate::rgb::{for_leds, parse_color};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::io::{Error, ErrorKind, Result};

pub type Rgb = [u8; 3];
pub type Picture = [u8; 384];
/// The only slot theme-set and theme-restore may write.
pub const SLOT: usize = 4;
/// Slots 0 through 89 are keys, stored as 15 columns of 6 rows.
const KEYS: usize = 90;
const ROWS: usize = 6;
/// Matrix positions the vendor sends: 378 of 384 bytes.
const SENT: usize = 378;
const CHUNK: usize = 56;

fn invalid(msg: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidInput, msg.into())
}

#[derive(Clone, Debug)]
pub struct Theme {
    name: String,
    /// Screen color per matrix slot. None is a slot without a key.
    keys: [Option<Rgb>; 128],
}

impl Theme {
    pub fn parse(file: &Value) -> Result<Self> {
        let top = file
            .as_object()
            .ok_or_else(|| invalid("Theme is not a JSON object"))?;
        let known = ["name", "colors", "default", "keys"];
        if let Some(field) = top.keys().find(|k| !known.contains(&k.as_str())) {
            return Err(invalid(format!("Unknown theme field {field:?}")));
        }
        let name = file["name"]
            .as_str()
            .filter(|n| !n.is_empty() && !n.chars().any(char::is_control))
            .ok_or_else(|| invalid("Theme needs a name"))?;
        let mut colors = BTreeMap::new();
        for (label, value) in file["colors"]
            .as_object()
            .ok_or_else(|| invalid("Theme needs colors"))?
        {
            let text = value.as_str().unwrap_or_default();
            let rgb = parse_color(text).map_err(|e| invalid(format!("Color {label:?}: {e}")))?;
            colors.insert(label.as_str(), rgb);
        }
        let color = |label: &str| {
            colors
                .get(label)
                .copied()
                .ok_or_else(|| invalid(format!("Color {label:?} is not defined")))
        };
        let default = color(file["default"].as_str().unwrap_or_default())?;

        let slots: BTreeMap<String, usize> = (0..KEYS)
            .filter(|&i| BASE[i] != 0)
            .map(|i| (position(i), i))
            .collect();
        let mut keys = [None; 128];
        for &i in slots.values() {
            keys[i] = Some(default);
        }
        let mut seen = vec![];
        for (label, list) in file["keys"]
            .as_object()
            .ok_or_else(|| invalid("Theme needs keys"))?
        {
            let rgb = color(label)?;
            let list = list
                .as_array()
                .ok_or_else(|| invalid(format!("Keys for {label:?} must be a list")))?;
            for key in list {
                let key = key.as_str().unwrap_or_default();
                let slot = *slots.get(key).ok_or_else(|| {
                    let names: Vec<_> = slots.keys().map(String::as_str).collect();
                    invalid(format!("Unknown key {key:?}. Keys: {}", names.join(", ")))
                })?;
                if seen.contains(&slot) {
                    return Err(invalid(format!("Key {key:?} is listed twice")));
                }
                seen.push(slot);
                keys[slot] = Some(rgb);
            }
        }
        Ok(Self {
            name: name.to_owned(),
            keys,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Screen color of a key, if the theme lights it.
    pub fn color(&self, slot: usize) -> Option<Rgb> {
        self.keys[slot]
    }

    /// The picture as stored: LED colors by matrix slot, black elsewhere.
    pub fn picture(&self) -> Picture {
        let mut out = [0; 384];
        for (slot, rgb) in self.keys.iter().enumerate() {
            if let Some(rgb) = rgb {
                out[slot * 3..slot * 3 + 3].copy_from_slice(&for_leds(*rgb));
            }
        }
        out
    }
}

/// _setLightPic in the v4 common driver. Seven 0c requests, byte 7 checksum.
fn frames(slot: u8, picture: &[u8; 384]) -> [[u8; 64]; 7] {
    std::array::from_fn(|page| {
        let start = page * CHUNK;
        let len = CHUNK.min(SENT - start);
        let mut out = [0; 64];
        out[..6].copy_from_slice(&[0x0c, slot, 255, page as u8, len as u8, u8::from(page == 6)]);
        out[7] = !out[..7].iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
        out[8..8 + len].copy_from_slice(&picture[start..start + len]);
        out
    })
}

/// One request of a slot 4 transfer. The private field makes `slot_frames` the
/// only source, so the device write path cannot be handed arbitrary bytes.
pub struct PictureFrame([u8; 64]);

impl PictureFrame {
    pub fn bytes(&self) -> &[u8; 64] {
        &self.0
    }
}

pub fn slot_frames(picture: &Picture) -> Result<[PictureFrame; 7]> {
    if picture[SENT..].iter().any(|&b| b != 0) {
        return Err(invalid("Picture uses positions that cannot be written"));
    }
    Ok(frames(SLOT as u8, picture).map(PictureFrame))
}

/// Lighting flags that show the theme slot.
pub fn show_args(brightness: Option<&str>) -> Vec<String> {
    let mut args = vec!["--mode".into(), "picture".into(), "--option".into(), SLOT.to_string()];
    if let Some(level) = brightness {
        args.extend(["--brightness".into(), level.into()]);
    }
    args
}

pub fn parse_slot(text: &str) -> Result<u8> {
    match text.as_bytes() {
        [n @ b'0'..=b'4'] => Ok(n - b'0'),
        _ => Err(invalid("--slot takes 0 to 4")),
    }
}

pub fn preview(theme: &Theme, slot: u8, ansi: bool) -> String {
    let mut out = format!(
        "PREVIEW ONLY. Nothing is sent.\n\n{}\n",
        theme.name
    );
    let mut used: BTreeMap<Rgb, usize> = BTreeMap::new();
    for row in 0..ROWS {
        let cells: Vec<_> = (row..KEYS)
            .step_by(ROWS)
            .filter_map(|i| theme.keys[i].map(|rgb| (i, rgb)))
            .collect();
        if cells.is_empty() {
            continue;
        }
        out.push(' ');
        for (i, rgb) in cells {
            *used.entry(rgb).or_default() += 1;
            let name = position(i);
            if ansi {
                let [r, g, b] = rgb;
                write!(out, " \x1b[38;2;{r};{g};{b}m{name}\x1b[0m").unwrap();
            } else {
                write!(out, " {name}").unwrap();
            }
        }
        out.push('\n');
    }
    out.push('\n');
    for (rgb, count) in used {
        let sent = hex(&for_leds(rgb));
        writeln!(out, "  {count:>2} keys  screen #{}  LED #{sent}", hex(&rgb)).unwrap();
    }
    writeln!(out, "\nRequests for picture slot {slot}").unwrap();
    for f in frames(slot, &theme.picture()) {
        writeln!(out, "  {} {}", hex(&f[..8]), hex(&f[8..])).unwrap();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shipped() -> Value {
        serde_json::from_str(include_str!("../themes/cyberpastel.json")).unwrap()
    }

    #[test]
    fn key_names_are_unique() {
        let mut names: Vec<_> = (0..KEYS).filter(|&i| BASE[i] != 0).map(position).collect();
        assert_eq!(names.len(), 68);
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 68);
    }

    #[test]
    fn shipped_theme_colors_every_key_and_nothing_else() {
        let picture = Theme::parse(&shipped()).unwrap().picture();
        let at = |slot: usize| hex(&picture[slot * 3..slot * 3 + 3]);
        // Esc, A, L Alt, Up. Slots from the captured base matrix.
        assert_eq!(at(1), "ff53f3");
        assert_eq!(at(9), "431dff");
        assert_eq!(at(17), "9360ff");
        assert_eq!(at(82), "2bffda");
        for slot in 0..128 {
            let lit = at(slot) != "000000";
            assert_eq!(lit, slot < KEYS && BASE[slot] != 0, "slot {slot}");
        }
    }

    #[test]
    fn frames_match_the_vendor_layout() {
        let mut picture = [0; 384];
        for (i, b) in picture.iter_mut().enumerate() {
            *b = (i % 251) as u8 + 1;
        }
        let all = frames(4, &picture);
        assert_eq!(all[0][..8], [0x0c, 4, 255, 0, 56, 0, 0, 0xb8]);
        assert_eq!(all[6][..8], [0x0c, 4, 255, 6, 42, 1, 0, 0xbf]);
        let mut joined: Vec<u8> = vec![];
        for (page, f) in all.iter().enumerate() {
            assert_eq!(f[3] as usize, page);
            assert_eq!(f[..8].iter().fold(0u8, |a, &b| a.wrapping_add(b)), 255);
            let len = f[4] as usize;
            joined.extend(&f[8..8 + len]);
            assert!(f[8 + len..].iter().all(|&b| b == 0));
            // The read allowlist refuses all of these.
            assert!(crate::packet(f[..5].try_into().unwrap()).is_err());
        }
        assert_eq!(joined, picture[..378]);
    }

    #[test]
    fn rejects_bad_themes() {
        assert!(Theme::parse(&json!([])).is_err());
        for (field, value) in [
            ("extra", json!(1)),
            ("name", json!("")),
            ("name", json!("\u{1b}[31m")),
            ("default", json!("mauve")),
            ("default", json!(null)),
            ("colors", json!({"purple": "7850D"})),
            ("keys", json!(null)),
            ("keys", json!({"mauve": ["Esc"]})),
            ("keys", json!({"cyan": ["Escape"]})),
            ("keys", json!({"cyan": ["Knob up"]})),
            ("keys", json!({"cyan": ["Esc"], "lilac": ["Esc"]})),
            ("keys", json!({"cyan": "Esc"})),
        ] {
            let mut file = shipped();
            file[field] = value.clone();
            assert!(Theme::parse(&file).is_err(), "{field} {value}");
        }
        for bad in ["5", "-1", "", "04"] {
            assert!(parse_slot(bad).is_err());
        }
    }

    #[test]
    fn preview_is_plain_without_ansi() {
        let theme = Theme::parse(&shipped()).unwrap();
        let text = preview(&theme, 4, false);
        assert!(!text.contains('\x1b'));
        assert!(text.contains(" Esc 1 2 3 4 5 6 7 8 9 0 - = Backspace Insert\n"));
        assert!(text.contains(" 1 keys  screen #f091eb  LED #ff53f3"));
        assert!(preview(&theme, 4, true).contains("\x1b[38;2;240;145;235mEsc\x1b[0m"));
    }
}
